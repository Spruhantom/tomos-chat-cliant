'use strict'

const test = require('node:test')
const assert = require('node:assert/strict')
const { HISTORY_INDEX_MARKER, ensureHistoryIndex } = require('./history-index')

const uuid = n => '00000000-0000-4000-8000-' + String(n).padStart(12, '0')

function fakeBee (initialEntries = []) {
  const entries = new Map(initialEntries)
  let flushCount = 0
  return {
    entries,
    get flushCount () { return flushCount },
    async get (key) {
      return entries.has(key) ? { key, value: entries.get(key) } : null
    },
    async put (key, value) {
      entries.set(key, value)
    },
    batch () {
      const pending = []
      return {
        put (key, value) { pending.push([key, value]) },
        async flush () {
          flushCount += 1
          for (const [key, value] of pending) entries.set(key, value)
        }
      }
    },
    async *createReadStream (options = {}) {
      const snapshot = [...entries.entries()]
        .filter(([key]) => options.lt === undefined || key < options.lt)
        .sort(([a], [b]) => a.localeCompare(b))
      for (const [key, value] of snapshot) yield { key, value }
    }
  }
}

test('migrates legacy messages in bounded batches and marks completion last', async () => {
  const legacy = Array.from({ length: 600 }, (_, index) => {
    const id = uuid(index + 1)
    return [id, { id, createdAt: index + 100, ciphertext: 'AQID' }]
  })
  const bee = fakeBee(legacy)

  await ensureHistoryIndex(bee, 256)

  assert.equal(bee.flushCount, 3)
  assert.equal(bee.entries.get(HISTORY_INDEX_MARKER).version, 1)
  for (const [, record] of legacy) {
    const key = 'history:' + String(record.createdAt).padStart(16, '0') + ':' + record.id
    assert.deepEqual(bee.entries.get(key), record)
  }
})

test('migration is idempotent after its completion marker is present', async () => {
  const bee = fakeBee([[HISTORY_INDEX_MARKER, { version: 1 }]])
  await ensureHistoryIndex(bee)
  assert.equal(bee.flushCount, 0)
})

test('migration skips malformed legacy records and unrelated keys', async () => {
  const bee = fakeBee([
    [uuid(1), { id: uuid(1), createdAt: 1 }],
    [uuid(2), { id: uuid(2), createdAt: -1 }],
    ['not-a-uuid', { id: 'not-a-uuid', createdAt: 3 }],
    ['meta:other', { value: true }]
  ])
  await ensureHistoryIndex(bee)
  assert.equal(bee.flushCount, 1)
  assert.equal([...bee.entries.keys()].filter(key => key.startsWith('history:')).length, 1)
})
