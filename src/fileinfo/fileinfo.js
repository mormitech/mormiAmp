let GENRES = []
const $ = (id) => document.getElementById(id)
const FIELDS = ['title', 'artist', 'album', 'year', 'track', 'comment']

function formatSize(bytes) {
  if (!bytes) return ''
  return bytes >= 1048576 ? `${(bytes / 1048576).toFixed(2)} MB` : `${Math.round(bytes / 1024)} KB`
}

function setNote(text, ok) {
  $('note').textContent = text || ''
  $('note').className = 'note' + (ok ? ' ok' : '')
}

function row(label, value) {
  const el = document.createElement('div')
  const k = document.createElement('span')
  k.className = 'k'
  k.textContent = label
  el.append(k, document.createTextNode(value))
  return el
}

function fill(data) {
  $('filename').value = data.path || data.name || ''
  $('filename').title = $('filename').value
  for (const f of FIELDS) $(f).value = data.tags[f] || ''

  // The genre may be a free-form value that is not in the ID3v1 list
  const select = $('genre')
  select.innerHTML = ''
  const genres = ['', ...GENRES]
  if (data.tags.genre && !genres.includes(data.tags.genre)) genres.push(data.tags.genre)
  for (const g of genres) {
    const option = document.createElement('option')
    option.value = option.textContent = g
    select.appendChild(option)
  }
  select.value = data.tags.genre || ''

  const info = $('info')
  info.innerHTML = ''
  if (data.info[0]) info.appendChild(row('Format:', data.info[0]))
  const rest = data.info.slice(1).join(', ')
  if (rest) info.appendChild(row('Stream:', rest))
  if (data.length) info.appendChild(row('Length:', data.length))
  if (data.size) info.appendChild(row('Size:', formatSize(data.size)))
  if (data.tagTypes.length) info.appendChild(row('Tags:', data.tagTypes.join(', ')))

  const editable = !!data.editable
  for (const f of [...FIELDS, 'genre']) $(f).disabled = !editable
  $('update').disabled = !editable
  $('remove').disabled = !editable
  setNote(data.error || data.note)
}

async function load() {
  const data = await window.fileInfo.load()
  if (!data) return
  if (data.error) {
    data.tags = {}
    data.info = []
    data.tagTypes = []
    data.editable = false
  }
  fill(data)
}

async function run(action, message) {
  try {
    await action()
    await load()
    setNote(message, true)
  } catch (err) {
    setNote(String((err && err.message) || err).replace(/^Error invoking remote method '[^']+': (Error: )?/, ''))
  }
}

$('update').addEventListener('click', () =>
  run(() => {
    const tags = {}
    for (const f of FIELDS) tags[f] = $(f).value
    tags.genre = $('genre').value
    return window.fileInfo.save(tags)
  }, 'ID3 tag updated.')
)
$('remove').addEventListener('click', () => run(() => window.fileInfo.remove(), 'ID3 tag removed.'))
$('close').addEventListener('click', () => window.fileInfo.close())
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') window.fileInfo.close()
})

fetch('./genres.json')
  .then((r) => r.json())
  .then((list) => { GENRES = list })
  .catch(() => {})
  .then(load)
