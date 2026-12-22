<!-- ovs-guide: {"title":"Captions and text","about":"Caption items on the timeline (add_caption) and caption or text scenes: word-by-word social captions, kinetic text, typewriters, fitting text, safe areas, Korean and other scripts."} -->
# Captions and text

**Caption items** (`add_caption(text, startSec, durationSec)`) are plain subtitles on a caption track: use them for
speech the user wants subtitled, one or two lines at a time, each on screen while it is said. `generate` with a
speech-to-text model (`list_models("speech-to-text")`) makes them from the audio of a clip that is on the timeline.
Do it after the cutting: each clip of the file (trimmed, cut in pieces, sped up) gets the words it plays then. One that plays
backwards gets none; the job's `note` says so.
Keep them all on one caption track: `add_caption` without `track` does, and refuses where one is already.
**Many lines, or how they look**: `set_captions` writes, changes and deletes any number of lines in one edit, and sets the
look of the whole track (`look`) or of one line (`lines[].look`): font, size, weight, colours, outline, box, shadow, place,
width, align. A track with a look is drawn the same in the preview and the render, and long lines wrap (Korean between
words); one without a look keeps the plain text of older projects. Change a look rather than writing a scene for subtitles.

**Titles and texts**: start from a text template, not from an empty file. `add_scene({ example: "text-headline.html", props:
{ title: "…" }, track, startSec, durationSec })` copies it into the project and puts it on the timeline; the user can then
change every field in the studio. `text-plain` (words anywhere), `text-headline`, `text-lower-third` (name and role),
`text-chapter` (a full card), `text-hook` (the first words of a short video), `text-tag` (place and time), `text-quote`.
`get_scene_example` lists each one's `fields`. They fit any frame size and Korean.
A scene of your own gets the same controls when its first line has `fields`: `<!-- ovs-example: {"title": "…", "about": "…",
"durationSec": 4, "props": {…}, "fields": [{"name": "title", "label": "Title", "kind": "text", "lines": 2}]} -->`; kinds:
text, number (min, max, step, unit), color, toggle, font, choice (options: value, label), place. Words in other languages go in
`"i18n": {"ko": {"title": "…", "props": {…}, "labels": {"title": "제목"}, "options": {"<field>": {"<value>": "…"}}}}`. Mark the element that shows a
text with `data-text="<prop>"`: a double click on it in the picture edits it there.

**Styled captions** (short-video style, the word being spoken highlighted) are a scene: start from
`captions-social.html` and give it word timings as props (`{"words": [["This", 0], ["is", 0.25], …]}`, seconds from
the scene's start; take them from the transcript). Show two or three words at a time, big (90–120 px at 1080p), with a
dark outline (`-webkit-text-stroke` with `paint-order: stroke fill`) so they read over any footage; keep them in the
lower third and inside the safe area.

**Text in motion.** `kinetic-text.html` (word by word with `ovs.splitWords` and `ovs.staggerProgress`),
`typewriter.html` (`ovs.typeOn`), `title-card.html`, `lower-third.html`, `quote-card.html`, `end-card.html`.
`ovs.splitLetters` keeps emoji and Hangul syllables whole.

**Fit and place.** `ovs.fitText(text, { width, height }, { family, weight, maxSize })` gives the largest size that fits a
box (long names, translated text); `ovs.safeArea(ovs.width, ovs.height, 'title')` gives the rectangle text should stay
in (5% in from each edge). Leave room for the platform's own buttons in vertical video (bottom 20%, right 15%).

**Fonts.** System fonts are always there ("Segoe UI", Arial; for Korean "Malgun Gothic"). A web font works over https
(`<link href="https://fonts.googleapis.com/css2?family=Noto+Sans+KR:wght@700&display=block" rel="stylesheet">`); the
frame waits for it. A font file in the project: `@font-face { src: url(...) }` with `ovs.asset` set from script, or a
relative URL in a folder scene.
