// The launcher: a list of instance profiles. Connecting opens an SSH tunnel
// and a window with that instance's own UI (see src-tauri/src/lib.rs).
const { invoke } = window.__TAURI__.core;

const list = document.getElementById('profiles');
const errorBox = document.getElementById('error');
const editor = document.getElementById('editor');
const addButton = document.getElementById('add');

let profiles = [];
let connections = {};
let connecting = null; // local port being connected
let editing = null; // index being edited, or -1 for a new profile

function showError(message) {
  errorBox.textContent = message ?? '';
  errorBox.hidden = !message;
}

function render() {
  list.replaceChildren(
    ...profiles.map((p, i) => {
      const li = document.createElement('li');
      const open = Object.hasOwn(connections, p.localPort);
      const live = connections[p.localPort] === true;
      const busy = connecting === p.localPort;

      const dot = document.createElement('span');
      dot.className = 'dot' + (live ? ' live' : '');
      dot.title = live ? 'Tunnel open' : busy ? 'Connecting' : open ? 'Reconnecting' : 'Not connected';

      const text = document.createElement('div');
      text.className = 'text';
      const name = document.createElement('strong');
      name.textContent = p.name;
      const where = document.createElement('span');
      where.className = 'where';
      where.textContent = `${p.sshHost} · ${p.remotePort} → localhost:${p.localPort}`;
      text.append(name, where);

      const edit = document.createElement('button');
      edit.className = 'ghost';
      edit.type = 'button';
      edit.textContent = 'Edit';
      edit.disabled = open || busy;
      edit.title = open ? 'Close its window to edit it' : 'Edit this instance';
      edit.onclick = () => openEditor(i);

      const go = document.createElement('button');
      go.className = 'primary';
      go.type = 'button';
      go.textContent = busy ? 'Connecting…' : live ? 'Show' : open ? 'Reconnecting…' : 'Connect';
      if (open && !live && !busy) go.title = 'Show the instance window';
      go.disabled = connecting !== null;
      go.onclick = () => connect(p);

      li.append(dot, text, edit, go);
      return li;
    }),
  );
  if (!profiles.length) {
    const li = document.createElement('li');
    li.className = 'empty';
    li.textContent = 'No instances yet.';
    list.append(li);
  }
}

async function refreshConnected() {
  try {
    connections = await invoke('connected');
    render();
  } catch {
    // Shown again on the next tick.
  }
}

async function connect(profile) {
  showError('');
  connecting = profile.localPort;
  render();
  try {
    await invoke('connect', { profile });
  } catch (e) {
    showError(String(e));
  } finally {
    connecting = null;
    await refreshConnected();
  }
}

function openEditor(index) {
  editing = index;
  const p = index >= 0 ? profiles[index] : { name: '', sshHost: '', remotePort: 7400, localPort: nextLocalPort() };
  editor.elements.name.value = p.name;
  editor.elements.sshHost.value = p.sshHost;
  editor.elements.remotePort.value = p.remotePort;
  editor.elements.localPort.value = p.localPort;
  document.getElementById('editor-title').textContent = index >= 0 ? `Edit ${p.name}` : 'New instance';
  document.getElementById('delete').hidden = index < 0;
  editor.hidden = false;
  addButton.hidden = true;
  editor.elements.name.focus();
}

function closeEditor() {
  editing = null;
  editor.hidden = true;
  addButton.hidden = false;
}

function nextLocalPort() {
  let port = 17400;
  while (profiles.some((p) => p.localPort === port)) port += 1;
  return port;
}

async function save(next) {
  try {
    await invoke('save_profiles', { profiles: next });
    profiles = next;
    showError('');
    closeEditor();
    render();
  } catch (e) {
    showError(String(e));
  }
}

editor.addEventListener('submit', (event) => {
  event.preventDefault();
  const f = editor.elements;
  const profile = {
    name: f.name.value.trim(),
    sshHost: f.sshHost.value.trim(),
    remotePort: Number(f.remotePort.value),
    localPort: Number(f.localPort.value),
  };
  const next = [...profiles];
  if (editing >= 0) next[editing] = profile;
  else next.push(profile);
  void save(next);
});

document.getElementById('cancel').onclick = () => {
  showError('');
  closeEditor();
};

document.getElementById('delete').onclick = () => {
  const p = profiles[editing];
  if (!confirm(`Delete the profile "${p.name}"? Nothing on the server changes.`)) return;
  void save(profiles.filter((_, i) => i !== editing));
};

addButton.onclick = () => openEditor(-1);

try {
  profiles = await invoke('list_profiles');
} catch (e) {
  showError(String(e));
}
render();
await refreshConnected();
setInterval(refreshConnected, 2000);
