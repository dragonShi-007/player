import test from 'node:test'
import assert from 'node:assert/strict'
import { alignment, alignCaptions } from '../../src/learning/align.js'

const lines = Array.from({length:10},(_,i)=>({text:'different words '+i,id:i,start:i*60,end:i*60+4,words:[],zh:'译文'}))
test('整体校正偏移与时间漂移，忽略异常匹配，不改变原文和译文',()=>{
  const speech = lines.map(r=>({...r,start:r.start*1.01+2}))
  speech[3].start += 12
  const plan = alignment(lines,speech)
  assert.equal(plan.matches,9)
  let saved
  const result = alignCaptions({segments:lines,language:'en'},plan,600,'k',{getItem(){},setItem(k,v){saved=v}})
  assert.ok(saved)
  assert.equal(result.segments[4].zh,'译文')
  assert.equal(result.segments[4].start,speech[4].start)
  assert.equal(lines[4].start,240)
})
test('重复句、低匹配、越界均不写入',()=>{
  assert.throws(()=>alignment(lines,[...lines,...lines]))
  assert.throws(()=>alignment(lines,lines.slice(0,2)))
  assert.throws(()=>alignCaptions({segments:lines,language:'en'},{rate:1,offset:-8},600,'k',{getItem(){},setItem(){assert.fail()}}),/超出/)
})
