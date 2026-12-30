// Demux on a dedicated thread. Only compressed packets cross into the MP4
// muxer. No decoder, encoder, full-file Blob or disk output is involved.
import { Input, CustomSource, MATROSKA, EncodedPacketSink, EncodedAudioPacketSource,
  EncodedVideoPacketSource, Output, Mp4OutputFormat, NullTarget } from 'mediabunny'

let sequence = 0
const waiting = new Map()
function request(type, data, transfer = []) {
  return new Promise(resolve => {
    const id = ++sequence
    waiting.set(id, resolve)
    postMessage({ type, id, ...data }, transfer)
  })
}

async function read(start, end) {
  if (end - start > 32 * 1024 ** 2) throw Error('MKV 数据块过大')
  const bytes = end - start > 1024 ** 2 ? new Uint8Array(end - start) : null
  for (let pos = start; pos < end;) {
    const length = Math.min(end - pos, 1024 ** 2)
    const { chunk } = await request('read', { start:pos, length })
    if (chunk.byteLength !== length) throw Error('视频分段不完整')
    if (!bytes) return new Uint8Array(chunk)
    bytes.set(new Uint8Array(chunk), pos - start)
    pos += length
  }
  return bytes
}

async function describe(track, index) {
  const codec = await track.getCodec()
  const video = track.isVideoTrack()
  const parameter = codec && await track.getCodecParameterString().catch(() => null)
  const mime = parameter ? `${video ? 'video' : 'audio'}/mp4; codecs="${parameter.replace(/^hev1\./, 'hvc1.')}"` : null
  const label = [index + 1, await track.getName() || await track.getLanguageCode(), codec?.toUpperCase()].join(' · ')
  return { index, codec, mime, label }
}

async function pump(track, start, kind) {
  const sink = new EncodedPacketSink(track)
  const first = start > 0 ? await sink.getKeyPacket(start) : null
  const codec = await track.getCodec()
  const source = kind === 'video' ? new EncodedVideoPacketSource(codec) : new EncodedAudioPacketSource(codec)
  const decoderConfig = await track.getDecoderConfig()
  const boxes = []
  const collect = bytes => boxes.push(bytes)
  const output = new Output({
    target: new NullTarget(),
    format: new Mp4OutputFormat({
      fastStart:'fragmented', minimumFragmentDuration:1,
      onFtyp:collect, onMoov:collect, onMoof:collect, onMdat:collect
    })
  })
  if (kind === 'video') output.addVideoTrack(source)
  else output.addAudioTrack(source)
  await output.start()
  let pending = 0, count = 0, packets = 0
  async function flush() {
    const data = new Uint8Array(boxes.reduce((size, box) => size + box.byteLength, 0))
    let at = 0
    for (const box of boxes) {
      data.set(box, at)
      at += box.byteLength
    }
    boxes.length = 0
    pending = packets = 0
    // The player acknowledges only when its playback buffer needs more data.
    await request('append', { kind, data }, [data.buffer])
  }
  for await (const packet of sink.packets(first || undefined)) {
    pending += packet.data.byteLength
    if (++packets > 8192 || pending > 64 * 1024 ** 2) throw Error('视频关键帧间隔过长')
    await source.add(packet, count++ ? undefined : { decoderConfig })
    if (boxes.length) await flush()
  }
  if (!count) throw Error('无法读取媒体轨道')
  await output.finalize()
  if (boxes.length) await flush()
}

async function play({ size, start }) {
  const input = new Input({
    formats:[MATROSKA],
    source:new CustomSource({ getSize:() => size, read, prefetchProfile:'network', maxCacheSize:4 * 1024 ** 2 })
  })
  try {
    const video = await input.getPrimaryVideoTrack()
    if (!video) throw Error('没有找到视频轨道')
    const audio = await input.getAudioTracks()
    if (audio.length > 128) throw Error('音轨数量超出限制')
    const duration = await input.getDurationFromMetadata()
    if (!Number.isFinite(duration) || duration <= 0) throw Error('MKV 缺少有效时长')
    const { index } = await request('tracks', {
      video:await describe(video, 0), audio:await Promise.all(audio.map(describe)), duration
    })
    const streams = [pump(video, start, 'video')]
    if (audio.length) streams.push(pump(audio[index], start, 'audio'))
    await Promise.all(streams)
    postMessage({ type:'end' })
  } finally {
    input.dispose()
  }
}

self.onmessage = ({ data }) => {
  if (data.type === 'play') {
    play(data).catch(error => postMessage({ type:'error', message:error.message }))
  } else {
    waiting.get(data.id)?.(data)
    waiting.delete(data.id)
  }
}
