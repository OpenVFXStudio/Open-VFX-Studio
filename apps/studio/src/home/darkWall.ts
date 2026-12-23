// What stands on the wall behind a project that has no picture yet: a dark room in the blue light of the program's opening.
// A picture like any other, so the film and the letters take its light and the real one spreads over it when it comes. It is in the
// project's frames on the film too, and `--home-dark` (home.css) in its card.
// (The bare green is for the next video and for the very first start only.)

const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900" viewBox="0 0 1600 900">
<defs>
<radialGradient id="l" gradientUnits="userSpaceOnUse" cx="470" cy="210" r="1250" gradientTransform="translate(0 40) scale(1 .8)">
<stop offset="0" stop-color="#3570b8"/><stop offset=".16" stop-color="#235392"/><stop offset=".36" stop-color="#122f5e"/><stop offset=".62" stop-color="#091833"/><stop offset="1" stop-color="#050912"/>
</radialGradient>
<radialGradient id="r" gradientUnits="userSpaceOnUse" cx="1430" cy="620" r="620"><stop offset="0" stop-color="#2f6cb8" stop-opacity=".34"/><stop offset="1" stop-color="#2f6cb8" stop-opacity="0"/></radialGradient>
<filter id="g" x="0" y="0" width="1" height="1"><feTurbulence type="fractalNoise" baseFrequency=".9" numOctaves="2" seed="7"/><feColorMatrix values="0 0 0 0 .5  0 0 0 0 .6  0 0 0 0 .8  .5 .5 0 0 -.42"/></filter>
</defs>
<rect width="1600" height="900" fill="url(#l)"/><rect width="1600" height="900" fill="url(#r)"/><rect width="1600" height="900" filter="url(#g)" opacity=".5"/>
</svg>`

export const DARK_WALL = `data:image/svg+xml,${encodeURIComponent(svg.replaceAll('\n', ''))}`
