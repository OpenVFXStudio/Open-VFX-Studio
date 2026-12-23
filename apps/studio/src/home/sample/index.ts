// What a new person sees before their first project: films of ours, drawn in code for our website (its `lib/film/worlds.ts`), as
// theirs will hang there. One plays on the wall, the others are on the film. Pictures only: none of it is a project.
import bars from './bars.jpg'
import bars2 from './bars2.jpg'
import desert from './desert.jpg'
import desert2 from './desert2.jpg'
import night from './night.jpg'
import nightLoop from './night.webm'
import sea from './sea.jpg'
import snow from './snow.jpg'
import snow2 from './snow2.jpg'

export const SAMPLE = {
  cover: night,
  loop: nightLoop,
  film: [
    { id: '', aspect: 21 / 9, pictures: [desert, desert2] },
    { id: '', aspect: 1, pictures: [bars, bars2] },
    { id: '', aspect: 9 / 16, pictures: [snow, snow2] },
    { id: '', aspect: 16 / 9, pictures: [sea] },
  ],
}
