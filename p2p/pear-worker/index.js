'use strict'

// Shared Bare worker. Native hosts supply a dedicated Pear/Hyperswarm X25519
// keypair and per-contact conversation keys derived from signed Pear identities.
// Both devices derive the same pair of device-writer Hypercores; each device
// writes only its own feed, and only end-to-end ciphertext enters Hyperbee.

const Corestore = require('corestore')
const Hyperbee = require('hyperbee')
const Hyperswarm = require('hyperswarm')
const goodbye = require('graceful-goodbye')
const path = require('bare-path')
const storage = require('bare-storage')
const { isBareKit } = require('which-runtime')
const { FrameDecoder, frame } = require('./protocol')

const argv = (index) => Bare.argv[index + (isBareKit ? 0 : 2)]
const storageDir = argv(0) || storage.persistent()
const decoder = new FrameDecoder()
const HISTORY_PAGE_SIZE = 40
const HISTORY_RESPONSE_BYTES = 48 * 1024
const HISTORY_INDEX_MARKER = 'meta:history-index-v1'
const HISTORY_INDEX_PREFIX = 'history:'
let commandQueue = Promise.resolve()
const conversations = new Map()
const openingConversations = new Map()
const trustedPeers = new Map()
const activeConnections = new Map()
let swarm = null
let localPublicKey = null
let localSecretKey = null
let closed = false

function emit (type, payload = {}) {
  if (!closed) Bare.IPC.write(frame(type, payload))
}

function decodeKey (value, label) {
  if (typeof value !== 'string' || !/^[a-f0-9]{64}$/i.test(value)) {
    throw new Error(label + ' must be a 32-byte hexadecimal key')
  }
  return Buffer.from(value, 'hex')
}

function historyIndexKey (createdAt, id) {
  return HISTORY_INDEX_PREFIX + String(createdAt).padStart(16, '0') + ':' + id
}

async function ensureHistoryIndex (bee) {
  const marker = await bee.get(HISTORY_INDEX_MARKER)
  if (marker && marker.value && marker.value.version === 1) return

  // Upgrade existing UUID-keyed messages once. Message IDs are random, so
  // timestamp ordering lives in a dedicated lexicographic secondary index.
  const legacy = []
  for await (const entry of bee.createReadStream()) {
    if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(entry.key)) continue
    const record = entry.value
    if (!record || typeof record.id !== 'string' || !Number.isSafeInteger(record.createdAt) || record.createdAt < 0) continue
    legacy.push(record)
  }
  for (const record of legacy) {
    await bee.put(historyIndexKey(record.createdAt, record.id), record)
  }
  await bee.put(HISTORY_INDEX_MARKER, { version: 1 })
}

async function ensureConversation (transportKey) {
  const existing = conversations.get(transportKey)
  if (existing) return existing
  const opening = openingConversations.get(transportKey)
  if (opening) return opening

  const conversationKey = trustedPeers.get(transportKey)
  if (!conversationKey) throw new Error('Conversation key is not available for this trusted contact')

  const pending = (async () => {
    const directory = path.join(storageDir, 'tomchat', 'conversations', transportKey)
    const store = new Corestore(directory, { primaryKey: conversationKey })
    try {
      await store.ready()

      // Both devices derive the same two feed keys from their shared
      // conversation key. Each device writes only to its own feed.
      const localBee = new Hyperbee(store.get({ name: 'tomchat-messages-' + localPublicKey.toString('hex') }), {
        keyEncoding: 'utf-8',
        valueEncoding: 'json'
      })
      const remoteBee = new Hyperbee(store.get({ name: 'tomchat-messages-' + transportKey }), {
        keyEncoding: 'utf-8',
        valueEncoding: 'json'
      })
      await Promise.all([localBee.ready(), remoteBee.ready()])
      await Promise.all([ensureHistoryIndex(localBee), ensureHistoryIndex(remoteBee)])
      const conversation = { store, localBee, remoteBee }
      conversations.set(transportKey, conversation)
      return conversation
    } catch (error) {
      await store.close()
      throw error
    }
  })()

  openingConversations.set(transportKey, pending)
  try {
    return await pending
  } finally {
    openingConversations.delete(transportKey)
  }
}

async function boot () {
  emit('backend:ready', {
    protocolVersion: 1,
    storage: 'per-contact-corestore-hyperbee',
    identityConfigurationRequired: true
  })
}

function configureIdentity (message) {
  if (swarm) throw new Error('TomChat Pear identity is already configured')
  if (!Array.isArray(message.trustedPeers) || message.trustedPeers.length > 10000) {
    message.secretKey = ''
    throw new Error('Trusted peer list is invalid')
  }

  const publicKey = decodeKey(message.publicKey, 'Local public key')
  const encodedSecretKey = message.secretKey
  message.secretKey = ''
  const secretKey = decodeKey(encodedSecretKey, 'Local secret key')
  const decodedPeers = []
  try {
    for (const peer of message.trustedPeers) {
      if (!peer || typeof peer !== 'object') throw new Error('Trusted peer entry is invalid')
      const remoteKey = decodeKey(peer.transportKey, 'Trusted peer key')
      const conversationKey = decodeKey(peer.conversationKey, 'Conversation key')
      peer.transportKey = ''
      peer.conversationKey = ''
      decodedPeers.push([remoteKey.toString('hex'), conversationKey])
    }
  } catch (error) {
    secretKey.fill(0)
    for (const [, conversationKey] of decodedPeers) conversationKey.fill(0)
    for (const peer of message.trustedPeers) {
      if (peer && typeof peer === 'object') {
        peer.transportKey = ''
        peer.conversationKey = ''
      }
    }
    throw error
  }

  localPublicKey = publicKey
  localSecretKey = secretKey
  for (const [transportKey, conversationKey] of decodedPeers) {
    trustedPeers.set(transportKey, conversationKey)
  }

  // The local secret key and pairwise conversation keys are supplied from
  // platform-secure storage and held only in this worker's process memory.
  swarm = new Hyperswarm({ keyPair: { publicKey, secretKey } })
  swarm.on('connection', async (connection, info) => {
    const transportKey = Buffer.from(info.publicKey || []).toString('hex')
    if (!trustedPeers.has(transportKey)) {
      if (info.ban) info.ban(true)
      connection.destroy(new Error('Peer key is not bound to a trusted TomChat contact'))
      emit('peer:rejected', { transportKey })
      return
    }

    connection.on('close', () => {
      if (activeConnections.get(transportKey) === connection) activeConnections.delete(transportKey)
      emit('peer:closed', { transportKey })
    })

    try {
      const conversation = await ensureConversation(transportKey)
      if (!trustedPeers.has(transportKey)) {
        connection.destroy(new Error('TomChat contact trust was revoked during connection setup'))
        return
      }
      activeConnections.set(transportKey, connection)
      connection.on('error', (error) => emit('peer:error', {
        transportKey,
        message: error.message
      }))
      conversation.store.replicate(connection)
      emit('peer:authorized', { transportKey })
    } catch (error) {
      connection.destroy(error)
      emit('peer:error', { transportKey, message: error.message })
    }
  })
  swarm.on('error', (error) => emit('backend:error', { message: error.message }))
  emit('identity:configured', { trustedPeerCount: trustedPeers.size })
}

async function handle (message) {
  switch (message.type) {
    case 'identity:configure':
      configureIdentity(message)
      return

    case 'swarm:join': {
      if (!swarm) throw new Error('Configure the TomChat identity before joining a swarm')
      const topic = decodeKey(message.topic, 'Swarm topic')
      const discovery = swarm.join(topic, { client: true, server: true })
      await discovery.flushed()
      emit('swarm:joined', { topic: message.topic })
      return
    }

    case 'peer:trust': {
      const transportKey = decodeKey(message.transportKey, 'Trusted peer key')
      const encodedConversationKey = message.conversationKey
      message.conversationKey = ''
      const conversationKey = decodeKey(encodedConversationKey, 'Conversation key')
      trustedPeers.set(transportKey.toString('hex'), conversationKey)
      emit('peer:trust-added', { transportKey: transportKey.toString('hex') })
      return
    }

    case 'peer:untrust': {
      const transportKey = decodeKey(message.transportKey, 'Peer key').toString('hex')
      const connection = activeConnections.get(transportKey)
      if (connection) connection.destroy()
      activeConnections.delete(transportKey)

      const opening = openingConversations.get(transportKey)
      if (opening) {
        try { await opening } catch {}
      }
      const conversation = conversations.get(transportKey)
      try {
        if (conversation) await conversation.store.close()
      } finally {
        if (conversation) conversations.delete(transportKey)
        const conversationKey = trustedPeers.get(transportKey)
        if (conversationKey) conversationKey.fill(0)
        trustedPeers.delete(transportKey)
      }
      emit('peer:trust-removed', { transportKey })
      return
    }

    case 'message:append': {
      const transportKey = decodeKey(message.transportKey, 'Peer key').toString('hex')
      if (!swarm || !trustedPeers.has(transportKey)) {
        throw new Error('Cannot append a message for an untrusted peer')
      }
      if (typeof message.id !== 'string' || !/^[0-9a-f-]{36}$/i.test(message.id) ||
          typeof message.ciphertext !== 'string' || !message.ciphertext ||
          Buffer.byteLength(message.ciphertext, 'utf8') > 24 * 1024 ||
          !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(message.ciphertext) ||
          typeof message.senderFingerprint !== 'string' ||
          !/^(?:[A-F0-9]{4} ){15}[A-F0-9]{4}$/.test(message.senderFingerprint) ||
          typeof message.createdAt !== 'number' || !Number.isSafeInteger(message.createdAt) || message.createdAt < 0) {
        throw new Error('Invalid encrypted message record')
      }
      const conversation = await ensureConversation(transportKey)
      const record = {
        id: message.id,
        ciphertext: message.ciphertext,
        senderFingerprint: message.senderFingerprint,
        createdAt: message.createdAt
      }
      const batch = conversation.localBee.batch()
      batch.put(record.id, record)
      batch.put(historyIndexKey(record.createdAt, record.id), record)
      await batch.flush()
      emit('message:stored', { transportKey, id: record.id })
      return
    }

    case 'message:list': {
      const transportKey = decodeKey(message.transportKey, 'Peer key').toString('hex')
      if (!trustedPeers.has(transportKey)) throw new Error('Cannot read an untrusted conversation')
      if (typeof message.requestId !== 'string' || !/^[0-9a-f-]{36}$/i.test(message.requestId)) {
        throw new Error('Invalid message history request ID')
      }
      if (message.cursor !== null && message.cursor !== undefined &&
          (typeof message.cursor !== 'string' || !/^history:\\d{16}:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(message.cursor))) {
        throw new Error('Invalid message history cursor')
      }
      const conversation = await ensureConversation(transportKey)
      const byId = new Map()
      let sourceHasMore = false
      for (const [bee, writerTransportKey] of [
        [conversation.localBee, localPublicKey.toString('hex')],
        [conversation.remoteBee, transportKey]
      ]) {
        const options = { gt: HISTORY_INDEX_PREFIX, reverse: true, limit: HISTORY_PAGE_SIZE + 1 }
        if (message.cursor) options.lt = message.cursor
        const entries = []
        for await (const entry of bee.createReadStream(options)) entries.push(entry)
        if (entries.length > HISTORY_PAGE_SIZE) sourceHasMore = true
        for (const entry of entries) {
          const record = entry.value
          if (record && typeof record.id === 'string' && !byId.has(record.id)) {
            byId.set(record.id, { ...record, writerTransportKey, sortKey: entry.key })
          }
        }
      }
      const ordered = [...byId.values()].sort((a, b) => b.sortKey.localeCompare(a.sortKey))
      const newestFirst = []
      let responseBytes = 0
      for (const entry of ordered) {
        if (newestFirst.length >= HISTORY_PAGE_SIZE) break
        const { sortKey, ...wireEntry } = entry
        const entryBytes = Buffer.byteLength(JSON.stringify(wireEntry))
        if (responseBytes + entryBytes > HISTORY_RESPONSE_BYTES) break
        newestFirst.push({ ...wireEntry, sortKey })
        responseBytes += entryBytes
      }
      const nextCursor = newestFirst.length
        ? newestFirst[newestFirst.length - 1].sortKey
        : null
      const result = newestFirst.reverse().map(({ sortKey, ...entry }) => entry)
      const hasMore = sourceHasMore || ordered.length > result.length
      emit('message:list-result', {
        transportKey,
        requestId: message.requestId,
        cursor: message.cursor || null,
        nextCursor,
        messages: result,
        hasMore
      })
      return
    }

    case 'backend:close':
      await shutdown()
      return

    default:
      throw new Error('Unknown TomChat worker command')
  }
}

Bare.IPC.on('data', (chunk) => {
  let messages
  try {
    messages = decoder.push(Buffer.from(chunk))
  } catch (error) {
    emit('backend:error', { message: error.message })
    return
  }
  commandQueue = commandQueue.then(async () => {
    for (const message of messages) await handle(message)
  }).catch((error) => emit('backend:error', { message: error.message }))
})

Bare.IPC.on('end', () => {
  shutdown().catch(() => {})
})

async function shutdown () {
  if (closed) return
  closed = true
  try {
    if (swarm) await swarm.destroy()
  } finally {
    try {
      await Promise.allSettled([...openingConversations.values()])
      await Promise.all([...conversations.values()].map(({ store }) => store.close()))
    } finally {
      conversations.clear()
      openingConversations.clear()
      if (localSecretKey) {
        localSecretKey.fill(0)
        localSecretKey = null
      }
      for (const conversationKey of trustedPeers.values()) conversationKey.fill(0)
      trustedPeers.clear()
      Bare.IPC.end()
    }
  }
}

goodbye(shutdown)
boot().catch((error) => emit('backend:fatal', { message: error.message }))
