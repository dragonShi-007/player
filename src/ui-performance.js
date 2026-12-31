import { ref } from 'vue'

// Per-session only. No sampling, storage or telemetry unless the panel is open.
export const showPerformance = ref(false)
