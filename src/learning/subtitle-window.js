// Index for variable-height subtitle rows. Unvisited rows use a conservative
// estimate. Update the prefix sums once per batch of ResizeObserver entries.
export class SubtitleWindow {
  constructor(count) {
    this.heights = []
    this.offsets = [0]
    this.grow(count)
  }

  get count() { return this.heights.length }

  grow(count) {
    // Appending a recognition must not invalidate measured rows or rebuild
    // the entire prefix sum for every new sentence.
    while (this.count < count) {
      this.offsets.push(this.offsets[this.count] + 104)
      this.heights.push(104)
    }
  }

  indexAt(top) {
    let low = 0, high = this.count
    while (low < high) {
      const mid = (low + high) >>> 1
      if (this.offsets[mid + 1] <= top) low = mid + 1
      else high = mid
    }
    return Math.min(low, this.count - 1)
  }

  range(top, height) {
    if (this.count <= 80) return [0, this.count]
    return [Math.max(0, this.indexAt(top) - 10), Math.min(this.count, this.indexAt(top + height) + 11)]
  }

  measure(changes, top) {
    const anchor = this.indexAt(top)
    const before = this.offsets[anchor]
    let first = this.count
    for (const [index, height] of changes) {
      if (index >= 0 && index < this.count && height > 0 && this.heights[index] !== height) {
        this.heights[index] = height
        first = Math.min(first, index)
      }
    }
    if (first === this.count) return null
    for (let i = first; i < this.count; i++) this.offsets[i + 1] = this.offsets[i] + this.heights[i]
    return top + this.offsets[anchor] - before
  }
}
