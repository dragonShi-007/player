import test from 'node:test'
import assert from 'node:assert/strict'
import { defaults, routesFor, prepareProfile } from '../../src/learning/ai-services.js'

test('four slots may be shared or assigned independently and default to local', () => {
  const settings = { profiles: ['speech','speech','translation','translation'].map((kind, i) => ({ id:String(i), profile:defaults(kind) })), routes:[0,1,2,3] }
  assert.equal(routesFor(settings,false).translation.id,'2')
  assert.equal(routesFor(settings,true).speech.id,'1')
  settings.routes = [1,1,null,2]
  assert.equal(routesFor(settings,false).speech.id,'1')
  assert.equal(routesFor(settings,false).translation,null)
  assert.equal(routesFor(settings,true).translation.id,'2')
  assert.deepEqual(routesFor(undefined,true),{ speech:null, translation:null })
  settings.routes[0] = 3
  assert.throws(() => routesFor(settings,false))
})

test('Bailian parameters validate language count, vocabulary and timeout before saving', () => {
  const form = { ...defaults('speech'), name:'ASR', languages:'zh, en，ja', hotwords:'{"DaoWave":50}' }
  assert.deepEqual(prepareProfile(form,0).hints,['zh','en','ja'])
  assert.deepEqual(prepareProfile(form,0).vocabulary,{DaoWave:50})
  for (const change of [{hotwords:'{"abc":6}'},{hotwords:'invalid'},{languages:'zh,en,ja,ko,fr'},{timeout:0}]) {
    assert.throws(() => prepareProfile({...form,...change},1),/模型 2/)
  }
})
