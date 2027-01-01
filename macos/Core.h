#pragma once
#include <stdint.h>
// Each nonzero retained view is returned exactly once, including failed opens.
char *dao_call(const char *request, uintptr_t view, void (*release)(uintptr_t));
void dao_free(char *reply);
uint64_t dao_revoke(void);
// A non-blocking redraw hint only. The renderer still checks mpv for changes.
uint64_t dao_frame_revision(void);
// RGBX in row-major order. Ignore byte 4 of each pixel. NULL means no new frame.
uint8_t *dao_frame(uint32_t width, uint32_t height, uint8_t force);
void dao_free_frame(uint8_t *pixels, uintptr_t count);
// 1 = rendered, 0 = unchanged, -1 = fall back. CVPixelBufferRef, borrowed.
int32_t dao_surface(void *buffer, uint8_t force);
