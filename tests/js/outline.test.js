import test from 'node:test'
import assert from 'node:assert/strict'
import { outline } from '../../src/learning/outline.js'

test('摘要只引用现有字幕，章节和摘录各自定位', () => {
  const rows = Array.from({length:40}, (_,i)=>({start:i, text:'Local music player '+i}))
  const result = outline(rows)
  assert.equal(result.chapters.length,4)
  assert.ok(result.keywords.includes('music'))
  for (const item of result.chapters) assert.equal(rows[item.quote].text,item.text)
  assert.deepEqual(outline([]).chapters,[])
})
