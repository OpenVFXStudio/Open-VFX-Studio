<!-- ovs-guide: {"title":"The animation kit","about":"Every helper in ovs.* (HTML) and @ovs/scene (React): interpolate, colours, springs, easings, noise and shake, sequencing, text, transitions, paths, safe areas; and how to time motion well."} -->
# The animation kit

The same functions in both kinds of scene (`ovs.<name>` in HTML, `import { … } from '@ovs/scene'` in React); each is a
pure function of time:
- `interpolate(value, inputRange, outputRange, { clamp = true, easing })`, `interpolateColors(value, inputRange,
  colors)` (hex, rgb(), hsl() in; rgba() out), `spring({ frame, fps, stiffness, damping, mass })` (0 → 1 with
  overshoot; pass the frames since it began).
- `Easing.linear` and `Easing.in|out|inOut` × `Sine Quad Cubic Quart Quint Expo Circ Back Elastic Bounce` (e.g.
  `Easing.outBack`), `cubicBezier(x1, y1, x2, y2)`, `steps(n, 'start'|'end')`.
- `noise(seed, x)`, `noise2(seed, x, y)` (smooth, −1..1), `wiggle(frame, { fps, freq, amp, rotate, seed })` → `{x, y,
  rotate}` for camera shake.
- `seriesAt(durations, frame)` → `{index, frame}`, `loopFrame(frame, duration, times?)`, `stagger(index, each,
  start?)`, `staggerProgress(frame, index, { each, duration, start, easing })` → 0..1 for item `index`.
- Text: `typeOn(text, progress)`, `splitWords(text)`, `splitLetters(text)` (emoji and Hangul stay whole),
  `countUp(from, to, progress, { decimals, separator })`, `fitText(text, { width, height? }, { family, weight,
  minSize, maxSize, lineHeight })` → the font size that fits.
- `transition(kind, progress, { direction })` → `{out, in}` styles for the outgoing and incoming layer; kinds `fade
  slide wipe zoom clockWipe blur`, directions `left right up down`.
- Shapes: `drawOn(pathLength, progress)` → stroke styles that draw a path on, `morph(pathA, pathB, t)` (paths with the
  same commands), `circleReveal(progress, { x, y })` → a clip-path mask.
- `safeArea(width, height, 'title'|'action')` → the rectangle text should stay in.

**Timing that reads well.**
- Write times in seconds and multiply by `fps` (`interpolate(frame, [0.2 * fps, 0.8 * fps], …)`), so the scene plays the
  same at 24, 30 or 60 fps.
- Things come in fast and settle (`Easing.outCubic`, `outBack` for a little overshoot, `spring` for a bounce); they
  leave faster than they came (`Easing.inCubic` over 0.3–0.5 s). `inOut` curves suit moves from one place to another.
- Stagger lists by 0.1–0.2 s an item (`staggerProgress`); a whole entrance usually fits in 0.5–1 s.
- Hold a title still long enough to read: about 0.3 s a word, at least 1.5 s.
- A transition (`transition('slide', t)`) puts `out` on the layer leaving and `in` on the layer coming in; drive `t`
  with an easing over 0.4–0.8 s (examples: `transitions.html`, `steps-react.tsx`).
