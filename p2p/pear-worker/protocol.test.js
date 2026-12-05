'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { FrameDecoder, frame, historyIndexKey, paginateHistoryEntries, parseFrame, parseMessage, MAX_FRAME_BYTES, validateHistoryCursor } = require('./protocol')

test('round-trips a length-prefixed versioned worker message', () => {
  const decoded = parseFrame(frame('backend:ready', { platform: 'android' }))
  assert.equal(decoded.version, 1)
  assert.equal(decoded.type, 'backend:ready')
  assert.equal(decoded.platform, 'android')
})

test('rejects unsupported protocol versions', () => {
  assert.throws(() => parseMessage(Buffer.from('{"version":2,"type":"hello"}')))
})

test('rejects malformed JSON and oversized frames', () => {
  assert.throws(() => parseMessage(Buffer.from('{')))
  assert.throws(() => frame('large', { payload: 'x'.repeat(MAX_FRAME_BYTES) }))
})

test('rejects truncated and inconsistent frame headers', () => {
  assert.throws(() => parseFrame(Buffer.from([0, 0, 0])))
  assert.throws(() => parseFrame(Buffer.from([0, 0, 0, 10, 123])))
})

test('does not permit empty message types', () => {
  assert.throws(() => frame(''))
})

test('payload cannot override the protocol envelope', () => {
  const decoded = parseFrame(frame('backend:ready', { version: 99, type: 'spoofed' }))
  assert.equal(decoded.version, 1)
  assert.equal(decoded.type, 'backend:ready')
})

test('decoder buffers partial frames and emits coalesced frames in order', () => {
  const decoder = new FrameDecoder()
  const first = frame('peer:authorized', { id: 'a' })
  const second = frame('peer:closed', { id: 'b' })
  assert.deepEqual(decoder.push(first.subarray(0, 2)), [])
  assert.deepEqual(decoder.push(Buffer.concat([first.subarray(2), second])), [
    { version: 1, type: 'peer:authorized', id: 'a' },
    { version: 1, type: 'peer:closed', id: 'b' }
  ])
})

function historyRecord (createdAt, id) {
  return { id, ciphertext: 'AQID', senderFingerprint: 'fingerprint', createdAt }
}

test('history index keys sort by timestamp and then stable message ID', () => {
  const older = historyIndexKey(9, '00000000-0000-4000-8000-000000000001')
  const newer = historyIndexKey(10, '00000000-0000-4000-8000-000000000001')
  assert.ok(older < newer)
  assert.equal(
    historyIndexKey(10, '00000000-0000-4000-8000-000000000002'),
    'history:0000000000000010:00000000-0000-4000-8000-000000000002'
  )
})

test('validates exclusive history cursors and rejects malformed values', () => {
  const cursor = historyIndexKey(42, '123e4567-e89b-12d3-a456-426614174000')
  assert.doesNotThrow(() => validateHistoryCursor(cursor))
  assert.doesNotThrow(() => validateHistoryCursor(null))
  assert.throws(() => validateHistoryCursor('history:not-a-cursor'))
  assert.throws(() => validateHistoryCursor('history:9007199254740992:123e4567-e89b-12d3-a456-426614174000'))
})

test('merges both feeds, removes duplicate IDs and returns a stable older-page cursor', () => {
  const first = historyRecord(1, '00000000-0000-4000-8000-000000000001')
  const second = historyRecord(2, '00000000-0000-4000-8000-000000000002')
  const third = historyRecord(3, '00000000-0000-4000-8000-000000000003')
  const local = [first, second, third].map(value => ({ key: historyIndexKey(value.createdAt, value.id), value }))
  const remoteDuplicate = { key: historyIndexKey(2, second.id), value: second }
  const page = paginateHistoryEntries([
    { writerTransportKey: 'local', entries: local },
    { writerTransportKey: 'remote', entries: [remoteDuplicate] }
  ], 2, 48 * 1024)
  assert.deepEqual(page.messages.map(message => message.id), [second.id, third.id])
  assert.equal(page.messages[0].writerTransportKey, 'local')
  assert.equal(page.nextCursor, historyIndexKey(2, second.id))
  assert.equal(page.hasMore, true)
})

test('history pagination handles exact page boundaries and empty pages', () => {
  const one = historyRecord(1, '00000000-0000-4000-8000-000000000001')
  const two = historyRecord(2, '00000000-0000-4000-8000-000000000002')
  const exact = paginateHistoryEntries([{
    writerTransportKey: 'local',
    entries: [one, two].map(value => ({ key: historyIndexKey(value.createdAt, value.id), value }))
  }], 2)
  assert.equal(exact.messages.length, 2)
  assert.equal(exact.hasMore, false)
  const empty = paginateHistoryEntries([{ writerTransportKey: 'local', entries: [] }])
  assert.deepEqual(empty.messages, [])
  assert.equal(empty.nextCursor, null)
  assert.equal(empty.hasMore, false)
})

test('deduplicates equivalent replicated records regardless of JSON property order', () => {
  const id = '00000000-0000-4000-8000-000000000098'
  const first = historyRecord(10, id)
  const reordered = {
    createdAt: 10,
    senderFingerprint: 'fingerprint',
    ciphertext: 'AQID',
    id
  }
  const page = paginateHistoryEntries([
    { writerTransportKey: 'local', entries: [{ key: historyIndexKey(10, id), value: first }] },
    { writerTransportKey: 'remote', entries: [{ key: historyIndexKey(10, id), value: reordered }] }
  ])
  assert.equal(page.messages.length, 1)
  assert.equal(page.messages[0].writerTransportKey, 'local')
})

test('rejects conflicting copies of an immutable message ID', () => {
  const id = '00000000-0000-4000-8000-000000000099'
  const first = historyRecord(10, id)
  const conflicting = { ...first, createdAt: 11 }
  assert.throws(() => paginateHistoryEntries([
    { writerTransportKey: 'local', entries: [{ key: historyIndexKey(10, id), value: first }] },
    { writerTransportKey: 'remote', entries: [{ key: historyIndexKey(11, id), value: conflicting }] }
  ]), /Conflicting history entries share message ID/)
})

test('rejects a single history entry larger than the response budget instead of returning a stuck cursor', () => {
  const record = { ...historyRecord(1, '00000000-0000-4000-8000-000000000010'), ciphertext: 'A'.repeat(128) }
  assert.throws(() => paginateHistoryEntries([{
    writerTransportKey: 'local',
    entries: [{ key: historyIndexKey(record.createdAt, record.id), value: record }]
  }], 40, 64), /single history entry exceeds the response byte budget/)
})

test('validates pagination limits', () => {
  assert.throws(() => paginateHistoryEntries([], 0), /limits must be positive/)
  assert.throws(() => paginateHistoryEntries([], 40, 0), /limits must be positive/)
})
