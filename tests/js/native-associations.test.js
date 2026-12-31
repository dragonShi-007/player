import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { documentTypes } from '../../scripts/build-native-mac.mjs'

test('Finder offers the native app as an alternate viewer for supported media', () => {
  const xml = documentTypes()
  assert.match(xml, /^<key>CFBundleDocumentTypes<\/key><array>/)
  assert.equal(xml.match(/<string>Alternate<\/string>/g).length, 4)
  assert.equal(xml.match(/<string>Viewer<\/string>/g).length, 4)
  for (const [kind, type] of [['video', 'public.movie'], ['audio', 'public.audio']]) {
    assert.ok(xml.includes('<string>' + type + '</string>'))
    const extensions = JSON.parse(readFileSync('src/learning/' + kind + '-extensions.json', 'utf8'))
    for (const ext of extensions) assert.ok(xml.includes('<string>' + ext + '</string>'), ext)
  }
  assert.doesNotMatch(xml, /public\.folder|public\.data|<string>\*<\/string>/)
})
