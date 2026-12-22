// The line icons of the Captions panel and the text library (24 px grid, round caps), drawn here as the others are.
export const PATHS = {
  plus: 'M12 5v14M5 12h14',
  more: 'M5.5 12h.01M12 12h.01M18.5 12h.01',
  chevron: 'M7 10l5 5 5-5',
  search: 'M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM15.3 15.3L20 20',
  close: 'M6.5 6.5l11 11M17.5 6.5l-11 11',
  replace: 'M4 8h13l-3-3M20 16H7l3 3',
  split: 'M12 4v16M4 9h4M4 15h4M16 9h4M16 15h4',
  join: 'M4 7h16M4 17h16M12 9.5v5M9.5 12.5L12 15l2.5-2.5',
  trash: 'M5 7h14M10 7V5h4v2M7 7l.8 12h8.4L17 7M10.3 10.5v5M13.7 10.5v5',
  text: 'M5 7V5h14v2M12 5v14M9 19h6',
  captions: 'M4.5 5h15a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM7 12h4M13.5 12H17M7 15.5h7',
  left: 'M4 6h16M4 10h10M4 14h16M4 18h10',
  center: 'M4 6h16M7 10h10M4 14h16M7 18h10',
  right: 'M4 6h16M10 10h10M4 14h16M10 18h10',
} as const
export type IconName = keyof typeof PATHS

export const Icon = ({ name }: { name: IconName }) => (
  <svg className={name === 'more' ? 'words-svg dots' : 'words-svg'} viewBox="0 0 24 24" aria-hidden="true">
    <path d={PATHS[name]} />
  </svg>
)
