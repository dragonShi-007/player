export const bandCount = 40

export function ringLevels(levels, output = new Float32Array(180)) {
  for (let index = 0; index < output.length; index += 1) {
    const position = index * levels.length / output.length
    const band = Math.floor(position)
    const fraction = position - band
    output[index] = levels[band] * (1 - fraction) + levels[(band + 1) % levels.length] * fraction
  }
  return output
}

// Band layout and dB mapping mirror src-tauri/media.rs so both decoders look the same.
const lowHz = 45
const highHz = 7000
const floorDb = -78
const rangeDb = 58
const tiltDbPerOctave = 2.5
const silenceDb = -140
// A full-scale sine reads 0 dB in Rust (Hann) but 20*log10(0.5 * 0.42) = -13.56 dB in AnalyserNode (Blackman).
const windowGainDb = 13.56

const bands = Array.from({ length: bandCount }, (_, index) => {
  const from = lowHz * (highHz / lowHz) ** (index / bandCount)
  const to = lowHz * (highHz / lowHz) ** ((index + 1) / bandCount)
  return { from, to, boost: tiltDbPerOctave * Math.log2(Math.sqrt(from * to) / 100) }
})

export function bandLevels(decibels, sampleRate, output = new Float32Array(bandCount)) {
  const lastBin = decibels.length - 1
  const binHz = sampleRate / 2 / decibels.length
  const at = bin => Math.max(silenceDb, decibels[Math.min(lastBin, bin)])
  bands.forEach(({ from, to, boost }, index) => {
    const first = from / binHz
    const last = to / binHz
    let value = silenceDb
    if (last - first < 2) {
      const position = (first + last) / 2
      const bin = Math.floor(position)
      const fraction = position - bin
      value = at(bin) * (1 - fraction) + at(bin + 1) * fraction
    } else {
      for (let bin = Math.round(first); bin <= Math.round(last); bin += 1) value = Math.max(value, at(bin))
    }
    output[index] = Math.min(1, Math.max(0, (value + windowGainDb + boost - floorDb) / rangeDb))
  })
  return output
}
