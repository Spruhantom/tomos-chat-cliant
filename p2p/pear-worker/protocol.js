'use strict'

const MAX_FRAME_BYTES = 64 * 1024
const PROTOCOL_VERSION = 1
const HEADER_BYTES = 4
const HISTORY_INDEX_PREFIX = 'history:'

function historyIndexKey (createdAt, id) {
  if (!Number.isSafeInteger(createdAt) || createdAt < 0 ||
      typeof id !== 'string' || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id)) {
    throw new Error('Invalid message metadata for history index')
  }
  return HISTORY_INDEX_PREFIX + String(createdAt).padStart(16, '0') + ':' + id
}

function validateHistoryCursor (cursor) {
  if (cursor === null || cursor === undefined) return
  const match = typeof cursor === 'string'
    ? /^history:(\d{16}):([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i.exec(cursor)
    : null
  if (!match || !Number.isSafeInteger(Number(match[1]))) throw new Error('Invalid message history cursor')
}

function sameHistoryRecord (left, right) {
  // Compare the persisted message schema, not JSON serialisation order.
  // Replicas may decode equivalent JSON objects with different key order.
  return left.id === right.id &&
    left.ciphertext === right.ciphertext &&
    left.senderFingerprint === right.senderFingerprint &&
    left.createdAt === right.createdAt
}

function paginateHistoryEntries (sources, pageSize = 40, maxBytes = 48 * 1024) {
  if (!Number.isSafeInteger(pageSize) || pageSize < 1 ||
      !Number.isSafeInteger(maxBytes) || maxBytes < 1) {
    throw new Error('History pagination limits must be positive safe integers')
  }

  const byId = new Map()
  let sourceHasMore = false
  for (const source of sources) {
    if (source.entries.length > pageSize) sourceHasMore = true
    for (const entry of source.entries) {
      const record = entry.value
      if (!record || typeof record.id !== 'string') continue
      const candidate = {
        ...record,
        writerTransportKey: source.writerTransportKey,
        sortKey: entry.key
      }
      const existing = byId.get(record.id)
      if (!existing) {
        byId.set(record.id, candidate)
        continue
      }

      // A message ID is immutable. Seeing it under a different index key or
      // with different content means the replicated history is inconsistent;
      // silently choosing one copy can make the cursor repeat or skip records.
      const { sortKey: existingKey, writerTransportKey: existingWriter, ...existingRecord } = existing
      const { sortKey: candidateKey, writerTransportKey: candidateWriter, ...candidateRecord } = candidate
      if (existingKey !== candidateKey ||
          !sameHistoryRecord(existingRecord, candidateRecord)) {
        throw new Error('Conflicting history entries share message ID ' + record.id)
      }
    }
  }

  const ordered = [...byId.values()].sort((a, b) => b.sortKey.localeCompare(a.sortKey))
  const newestFirst = []
  let responseBytes = 0
  for (const entry of ordered) {
    if (newestFirst.length >= pageSize) break
    const { sortKey, ...wireEntry } = entry
    const entryBytes = Buffer.byteLength(JSON.stringify(wireEntry))
    if (entryBytes > maxBytes && newestFirst.length === 0) {
      throw new Error('A single history entry exceeds the response byte budget')
    }
    if (responseBytes + entryBytes > maxBytes) break
    newestFirst.push({ ...wireEntry, sortKey })
    responseBytes += entryBytes
  }
  const nextCursor = newestFirst.length ? newestFirst[newestFirst.length - 1].sortKey : null
  const messages = newestFirst.reverse().map(({ sortKey, ...entry }) => entry)
  return { messages, nextCursor, hasMore: sourceHasMore || ordered.length > messages.length }
}

function parseMessage (buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length === 0 || buffer.length > MAX_FRAME_BYTES) {
    throw new Error('Invalid TomChat worker frame size')
  }
  let message
  try { message = JSON.parse(buffer.toString('utf8')) } catch {
    throw new Error('Invalid TomChat worker JSON frame')
  }
  if (!message || typeof message !== 'object' || Array.isArray(message)) {
    throw new Error('TomChat worker frame must be an object')
  }
  if (message.version !== PROTOCOL_VERSION || typeof message.type !== 'string') {
    throw new Error('Unsupported TomChat worker protocol version or message type')
  }
  return message
}

function frame (type, payload = {}) {
  if (typeof type !== 'string' || !type) throw new Error('Worker message type is required')
  const body = Buffer.from(JSON.stringify({ ...payload, version: PROTOCOL_VERSION, type }))
  if (body.length === 0 || body.length > MAX_FRAME_BYTES) throw new Error('TomChat worker frame is too large')
  const header = Buffer.alloc(HEADER_BYTES)
  header.writeUInt32BE(body.length, 0)
  return Buffer.concat([header, body])
}

function parseFrame (buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < HEADER_BYTES) throw new Error('Truncated TomChat worker frame header')
  const length = buffer.readUInt32BE(0)
  if (length === 0 || length > MAX_FRAME_BYTES || buffer.length !== HEADER_BYTES + length) {
    throw new Error('Invalid TomChat worker frame length')
  }
  return parseMessage(buffer.subarray(HEADER_BYTES))
}

class FrameDecoder {
  constructor () {
    this.pending = Buffer.alloc(0)
  }

  push (chunk) {
    if (!Buffer.isBuffer(chunk)) throw new Error('TomChat IPC chunks must be buffers')
    if (chunk.length) this.pending = this.pending.length
      ? Buffer.concat([this.pending, chunk])
      : Buffer.from(chunk)

    const messages = []
    while (this.pending.length >= HEADER_BYTES) {
      const length = this.pending.readUInt32BE(0)
      if (length === 0 || length > MAX_FRAME_BYTES) {
        this.pending = Buffer.alloc(0)
        throw new Error('Invalid TomChat worker frame length')
      }
      if (this.pending.length < HEADER_BYTES + length) break
      messages.push(parseMessage(this.pending.subarray(HEADER_BYTES, HEADER_BYTES + length)))
      this.pending = this.pending.subarray(HEADER_BYTES + length)
    }
    return messages
  }
}

module.exports = { FrameDecoder, HEADER_BYTES, HISTORY_INDEX_PREFIX, MAX_FRAME_BYTES, PROTOCOL_VERSION, frame, historyIndexKey, paginateHistoryEntries, parseFrame, parseMessage, validateHistoryCursor }
