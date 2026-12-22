// Put before every C file of ffmpeg on Windows (-FI in build.sh); ffmpeg's own files stay as they are.
// Microsoft's lrint family is a call into a Windows library for each value, and filters round every pixel with it: blur took four
// times as long. These are the same roundings (the processor's current mode, to nearest even) as one instruction.
#include <math.h>
#include <emmintrin.h>
#define lrintf(x) ((long)_mm_cvtss_si32(_mm_set_ss(x)))
#define lrint(x) ((long)_mm_cvtsd_si32(_mm_set_sd(x)))
#define llrintf(x) _mm_cvtss_si64(_mm_set_ss(x))
#define llrint(x) _mm_cvtsd_si64(_mm_set_sd(x))
