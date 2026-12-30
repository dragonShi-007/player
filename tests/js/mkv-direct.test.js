import test from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { BufferSource, EncodedPacketSink, Input, MATROSKA, MP4 } from 'mediabunny'
import { containsTime, directMkv, selectStreams } from '../../src/learning/mkv-playback.js'

test('直放根据库内文件选择，不按转换前的显示名称或总占用量判断', () => {
  const mkv = { path:'/test/电影.MKV', mediaBytes:26 * 1024 ** 3, bytes:27 * 1024 ** 3 }
  assert.ok(directMkv(mkv))
  assert.ok(!directMkv({ ...mkv, name:'电影.mkv', path:'/test/电影.mp4' }))
  assert.ok(!directMkv({ ...mkv, requiresRemux:true }))
  assert.ok(!directMkv(null))
})

test('保留原音轨顺序，优先已选音轨，不兼容时选择可直放的音轨', () => {
  const video = { mime:'video/mp4' }
  const audio = [{ mime:null }, { mime:'audio/mp4' }, { mime:'audio/mp4' }]
  const choose = index => selectStreams({ video, audio }, index, Boolean)
  assert.equal(choose(2).index, 2)
  assert.equal(choose(0).index, 1)
  assert.deepEqual(choose(0).tracks.map(t => t.disabled), [true, false, false])
  assert.equal(selectStreams({ video, audio:[] }, 0, Boolean).tracks.length, 0)
  assert.throws(() => selectStreams({ video, audio:[audio[0]] }, 0, Boolean), /音轨/)
  assert.throws(() => selectStreams({ video:{}, audio }, 0, Boolean), /视频编码/)
})

test('拖动至已缓存区间之间的空隙需要重新从关键帧读取', () => {
  const ranges = { length:2, start:i => [0.02, 100][i], end:i => [12, 110][i] }
  assert.ok(containsTime(ranges, 0))
  assert.ok(containsTime(ranges, 105))
  assert.ok(!containsTime(ranges, 55))
  assert.ok(!containsTime(ranges, 110))
})

async function packets(data, format, kind) {
  const input = new Input({ formats:[format], source:new BufferSource(data) })
  try {
    const track = kind === 'video' ? await input.getPrimaryVideoTrack() : await input.getPrimaryAudioTrack()
    const bytes = []
    for await (const packet of new EncodedPacketSink(track).packets()) bytes.push(Buffer.from(packet.data))
    return bytes
  } finally { input.dispose() }
}

async function checkPackets(t, videoArgs) {
  const folder = mkdtempSync(join(tmpdir(), 'dao-mkv-'))
  t.after(() => rmSync(folder, { recursive:true, force:true }))
  const file = join(folder, 'sample.mkv')
  const result = spawnSync('ffmpeg', ['-nostdin', '-loglevel', 'error', '-f', 'lavfi', '-i',
    'testsrc2=size=160x90:rate=12:duration=4', '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo',
    '-t', '4', '-c:v', ...videoArgs, '-g', '12', '-c:a', 'aac', file])
  if (result.error?.code === 'ENOENT' || /Unknown encoder|Unknown input format/i.test(String(result.stderr))) {
    return t.skip('需要带对应编码器与 lavfi 的 FFmpeg')
  }
  assert.equal(result.status, 0, String(result.stderr))
  const data = readFileSync(file)
  const chunks = { video:[], audio:[] }
  globalThis.self = {}
  t.after(() => { delete globalThis.self; delete globalThis.postMessage })
  await import(`../../src/learning/mkv-worker.js?encoder=${videoArgs[0]}`)
  await new Promise((resolve, reject) => {
    const send = data => self.onmessage({ data })
    globalThis.postMessage = ({ type, id, kind, data:part, start, length, message }) => {
      if (type === 'error') return reject(Error(message))
      if (type === 'end') return resolve()
      if (type === 'read') {
        assert.ok(length <= 1024 ** 2)
        return send({ id, chunk:data.subarray(start, start + length) })
      }
      if (type === 'append') chunks[kind].push(part)
      send({ id, index:0 })
    }
    send({ type:'play', size:data.length, start:0 })
  })
  for (const kind of ['video', 'audio']) {
    assert.ok(chunks[kind].length > 1)
    const before = await packets(data, MATROSKA, kind)
    const after = await packets(Buffer.concat(chunks[kind]), MP4, kind)
    assert.equal(after.length, before.length)
    assert.ok(after.every((packet,i) => packet.equals(before[i])))
  }
}

test('分段直放逐包保留 H.264 和 AAC，不重新编码', { timeout:20000 }, t =>
  checkPackets(t, ['libx264']))

test('分段直放逐包保留 10 位 HEVC 和 AAC，不重新编码', { timeout:20000 }, t =>
  checkPackets(t, ['libx265', '-pix_fmt', 'yuv420p10le', '-x265-params', 'pools=1:frame-threads=1:log-level=error']))
