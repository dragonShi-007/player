// Keep full grid rows mounted so a partial last row never moves between columns.
export function virtualRange(length, columns, pitch, offset, height, extra) {
  const rows = Math.ceil(length / columns)
  const first = Math.max(0, Math.min(rows - 1, Math.floor(offset / pitch)) - extra)
  const end = Math.min(rows, Math.max(first + 1, Math.ceil((offset + height) / pitch) + extra))
  return { start:first * columns, end:Math.min(length,end * columns),
    top:first * pitch, bottom:(rows - end) * pitch }
}
