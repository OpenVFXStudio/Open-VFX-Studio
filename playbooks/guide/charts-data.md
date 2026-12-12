<!-- ovs-guide: {"title":"Charts, numbers and data","about":"Bar and line charts, counters and data-driven scenes: d3 with nothing installed, data as props, staggered reveals, number formats, readable layouts."} -->
# Charts, numbers and data

Charts are HTML scenes (see `get_guide("scenes-html")`). Start from `bar-chart.html` (d3 scales and axes, bars growing one
after another), `line-chart.html` (a line drawing itself on, the area fading in, a label on the last point) or
`counter.html` (a number counting up).

**Data as props.** Put the numbers in `add_scene(props)` (`{"data": [["Jan", 12], ["Feb", 19]]}`) and read them from
`ovs.props` in `ovs.onFrame`, rebuilding only when they change (compare `JSON.stringify`). The user can then change the
numbers without new code. For data from the web, see "Data that loads" in `scenes-html`.

**d3 with nothing installed:** `<script type="module">import * as d3 from 'd3'</script>`. Use d3 for scales, axes,
shapes and layout, not for motion: draw each frame from `frame` (`ovs.staggerProgress`, `ovs.interpolate`), never with
`d3.transition()` timings you cannot see.

**Reveals.** Grow bars from the baseline one after another (stagger 0.1–0.2 s, each 0.5–0.7 s, `Easing.outCubic`); count
values up with them (`ovs.countUp(0, value, t, { separator: ',' })`); draw lines on with `ovs.drawOn(path.getTotalLength(),
t)`. Give the viewer a beat on the finished chart before the scene ends.

**Readable.** At 1080p, axis labels at least 28 px, values 30 px or more, a title 48–60 px; at most 6–8 bars or one or two
lines; units in the title or the axis. Keep text inside `ovs.safeArea(ovs.width, ovs.height, 'title')`. Check the last
frame with `get_frame`: nothing overlaps, every label is readable over the footage (a card behind the chart helps).
