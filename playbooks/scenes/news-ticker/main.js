// Fills the ticker from the scene's props on every frame (props may change while the user edits).
const items = document.getElementById('items')
let shown = null
ovs.onFrame(() => {
  document.getElementById('label').textContent = ovs.props.label ?? 'BREAKING'
  const headlines = ovs.props.headlines ?? ['OVS renders HTML scenes', 'Agents write motion graphics', 'Every frame is exact']
  const key = JSON.stringify(headlines)
  if (key === shown) return
  items.replaceChildren(...headlines.map((h) => Object.assign(document.createElement('span'), { textContent: h })))
  shown = key
})
