'use strict'

const HISTORY_INDEX_PREFIX = 'history:'
const HISTORY_INDEX_MARKER = 'meta:history-index-v1'
const LEGACY_MESSAGE_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

async function ensureHistoryIndex (bee, batchSize = 256) {
  if (!Number.isSafeInteger(batchSize) || batchSize < 1) {
    throw new Error('History index batch size must be a positive safe integer')
  }

  const marker = await bee.get(HISTORY_INDEX_MARKER)
  if (marker && marker.value && marker.value.version === 1) return

  // UUID message keys sort before "history:". Restrict the migration scan to
  // that legacy key range so newly written secondary-index keys cannot extend
  // the iterator while we migrate in bounded batches.
  let batch = bee.batch()
  let pending = 0
  for await (const entry of bee.createReadStream({ lt: HISTORY_INDEX_PREFIX })) {
    if (!LEGACY_MESSAGE_ID.test(entry.key)) continue
    const record = entry.value
    if (!record || typeof record.id !== 'string' || !LEGACY_MESSAGE_ID.test(record.id) ||
        record.id.toLowerCase() !== entry.key.toLowerCase() ||
        !Number.isSafeInteger(record.createdAt) || record.createdAt < 0) continue

    const key = HISTORY_INDEX_PREFIX + String(record.createdAt).padStart(16, '0') + ':' + record.id
    batch.put(key, record)
    pending += 1
    if (pending >= batchSize) {
      await batch.flush()
      batch = bee.batch()
      pending = 0
    }
  }

  if (pending > 0) await batch.flush()
  // Write the marker only after every chunk has committed. If interrupted,
  // the next startup safely overwrites the same deterministic index keys.
  await bee.put(HISTORY_INDEX_MARKER, { version: 1 })
}

module.exports = { HISTORY_INDEX_MARKER, ensureHistoryIndex }
