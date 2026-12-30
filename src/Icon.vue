<script setup>
defineProps({ name: { type: String, required: true }, size: { type: Number, default: 20 } })
const strokes = {
  pin: 'M14 3l7 7-3 1-4 4v4l-9-9h4l4-4zM10 14l-7 7',
  home: 'M3 10.3 10.5 4q1.5-1.3 3 0L21 10.3v8.2Q21 21 18.5 21h-13Q3 21 3 18.5ZM9 16h6',
  find: 'M17.5 10.5a7 7 0 1 1-14 0 7 7 0 1 1 14 0ZM16 16l5 5',
  arrow: 'M9 5l7 7-7 7',
  edit: 'M4 16 16 4q2-2 4 0t0 4L8 20l-5 1Zm10-10 4 4',
  artist: 'M8 8a4 4 0 1 0 8 0 4 4 0 1 0-8 0M4 21v-2a8 5 0 0 1 16 0v2',
  disc: 'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0M9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0M6 12a6 6 0 0 1 6-6',
  settings: 'M10 2h4l.6 2.5 2.2 1.3 2.5-.7 2 3.5-1.9 1.9v3l1.9 1.9-2 3.5-2.5-.7-2.2 1.3L14 22h-4l-.6-2.5-2.2-1.3-2.5.7-2-3.5 1.9-1.9v-3L2.7 8.6l2-3.5 2.5.7 2.2-1.3ZM8.5 12a3.5 3.5 0 1 0 7 0 3.5 3.5 0 1 0-7 0',
  landscape: 'M3 19 10 5l7 14H3Zm11-6 2-4 6 10h-5M16 5a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
  check: 'M4 12l5 5L20 6',
  sequence: 'M4 6h12m-12 6h8m-8 6h7m5-5 5 3-5 3Z',
  shuffle: 'M3 6h3c6 0 6 12 12 12h3m-3-3 3 3-3 3M3 18h3c2 0 3-1 4-3m4-6c1-2 2-3 4-3h3m-3-3 3 3-3 3',
  repeat: 'M4 11V9q0-3 3-3h13m-3-3 3 3-3 3m3 4v2q0 3-3 3H4m3-3-3 3 3 3',
  single: 'M4 11V9q0-3 3-3h13m-3-3 3 3-3 3m3 4v2q0 3-3 3H4m3-3-3 3 3 3m4-10 2-1v5',
  equalizer: 'M4 10v4m4-9v14m4-11v8m4-13v18m4-12v6',
  previousSong: 'M5 5v14M18 5.5q1-.6 1 .7v11.6q0 1.3-1 .7L8 12Z',
  nextSong: 'M19 5v14M6 5.5q-1-.6-1 .7v11.6q0 1.3 1 .7L16 12Z',
  lock: 'M6.5 9h11q3 0 3 3v6q0 3-3 3h-11q-3 0-3-3v-6q0-3 3-3ZM7 9V7a5 5 0 0 1 10 0v2m-5 4v3',
  sliders: 'M3 6h4m4 0h10M3 12h10m4 0h4M3 18h4m4 0h10M7 6a2 2 0 1 0 4 0 2 2 0 1 0-4 0M13 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0M7 18a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
  desktop: 'M4 4h16q2 0 2 2v9q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM12 17v4m-4 0h8M6 12h12m-9-4h6',
  folder: 'M3 18V5a1 1 0 0 1 1-1h5l2.5 3H20a1 1 0 0 1 1 1v2M3 19l2.8-8H22l-2.8 8a1.5 1.5 0 0 1-1.5 1H4.4A1.4 1.4 0 0 1 3 19Z',
  sun: 'M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0Z',
  moon: 'M21 14A9.4 9.4 0 0 1 10 3 9.4 9.4 0 1 0 21 14Z',
  keyboard: 'M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2ZM6 9h.1M10 9h.1M14 9h.1M18 9h.1M6 12h.1M10 12h.1M14 12h.1M18 12h.1M8 15h8',
  captions: 'M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM6 12h3m4 0h5M6 16h7m4 0h1',
  captionsOff: 'M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2Zm2 8h3m4 0h5M3 3l18 18',
  import: 'M12 16V3m-5 5 5-5 5 5M3 15v4q0 2 2 2h14q2 0 2-2v-4',
  download: 'M12 3v13l5-5m-5 5-5-5M3 16v3q0 2 2 2h14q2 0 2-2v-3',
  close: 'M6 6l12 12M18 6 6 18',
  trash: 'M3 6h18M8 6V4h8v2m3 0-1 14H6L5 6m4 4v6m6-6v6',
  volume: 'M11 4 5 9H2v6h3l6 5ZM15 9q3 3 0 6m3-9q6 6 0 12',
  muted: 'M11 4 5 9H2v6h3l6 5ZM16 9l6 6m0-6-6 6',
  pip: 'M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM11 11h8v6h-8ZM5 7l3 3m-3 0h3V7',
  dock: 'M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM12 12h7v5h-7ZM6 11V7h4m-4 0 4 4',
  expand: 'M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5',
  shrink: 'M4 9h5V4m6 0v5h5m0 6h-5v5m-6 0v-5H4',
  back: 'M5 3v5h5M5 8a9 9 0 1 1-1 8',
  next: 'M19 3v5h-5m5 0a9 9 0 1 0 1 8',
  sparkle: 'M10 3C9 9 8 11 2 12c6 1 7 3 8 9 1-6 2-8 8-9-6-1-7-3-8-9ZM19 2v6m-3-3h6',
  shield: 'M12 2 4 5v6c0 5 3 8 8 11 5-3 8-6 8-11V5ZM9 12l2 2 4-5',
  film: 'M6 4h12q3 0 3 3v10q0 3-3 3H6q-3 0-3-3V7q0-3 3-3ZM10 9l5 3-5 3Z',
  music: 'M9 17V6q0-1 .9-1.2l9-1.8Q20 3 20 4v11M9 9l11-2M9 17a3.3 2.8-20 1 1-6.2 2A3.3 2.8-20 1 1 9 17Zm11-2a3.3 2.8-20 1 1-6.2 2A3.3 2.8-20 1 1 20 15Z',
  tasks: 'M10 4H6q-3 0-3 3v10q0 3 3 3h12q3 0 3-3v-4M8 12l3 3 9-10',
  list: 'M4 6h11M4 12h9M4 18h6M19 16V8l3 1M19 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z',
  panel: 'M4 4h16q1 0 1 1v14q0 1-1 1H4q-1 0-1-1V5q0-1 1-1Zm11 0v16',
  play: 'M6 5q0-2 2-1l12 7q2 1 0 2L8 20q-2 1-2-1Z',
  pause: 'M6.5 5q0-1 1-1H9q1 0 1 1v14q0 1-1 1H7.5q-1 0-1-1Zm8 0q0-1 1-1H17q1 0 1 1v14q0 1-1 1h-1.5q-1 0-1-1Z',
}
</script>

<template>
  <svg class="dao-icon" :data-icon="name" :width="size" :height="size" viewBox="0 0 24 24" aria-hidden="true" stroke="currentColor" :stroke-width="size < 18 ? 2 : 1.8" stroke-linecap="round" stroke-linejoin="round" fill="none">
    <path :d="strokes[name]" :fill="['play', 'pause'].includes(name) ? 'currentColor' : 'none'" />
    <text v-if="['back', 'next'].includes(name)" x="12" y="17" text-anchor="middle" stroke="none" fill="currentColor" font-size="11" font-weight="650">5</text>
  </svg>
</template>
