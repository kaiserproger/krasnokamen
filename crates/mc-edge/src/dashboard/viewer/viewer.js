const byId = id => document.getElementById(id);
const number = new Intl.NumberFormat('en-US', { maximumFractionDigits: 2 });
const count = value => value == null ? '—' : number.format(value);
const elapsed = ms => `${(ms / 1000).toFixed(2)} s`;

function element(tag, text) {
  const item = document.createElement(tag);
  if (text !== undefined) item.textContent = text;
  return item;
}

function health(id, h) {
  const cpu = h.cgroup_cpu_percent;
  const rss = h.rss_bytes;
  const entries = [
    ['TPS', count(h.tps)], ['MSPT', count(h.mspt)], ['MSPT p95', count(h.mspt_p95)],
    ['MSPT p99', count(h.mspt_p99)], ['Cgroup CPU', cpu == null ? '—' : `${count(cpu)}%`],
    ['RSS', rss == null ? '—' : `${count(rss / 1048576)} MiB`], ['Players', count(h.players)],
    ['Chunks', count(h.chunks)], ['Entities', count(h.entities)], ['Tick', count(h.tick)],
    ['Skipped ticks', count(h.skipped_ticks)], ['Input drops', count(h.input_drops)],
  ];
  const list = byId(id);
  entries.forEach(([label, value], index) => {
    let field = list.children[index];
    if (!field) {
      field = element('div');
      field.append(element('dt', label), element('dd'));
      list.append(field);
    }
    if (field.lastChild.textContent !== value) field.lastChild.textContent = value;
  });
}

// One in-flight operation. A command supersedes a status read; a late response
// must not put a disconnected session or the preceding capture back on screen.
let token = '';
let request, timer, clock, current, attemptedId, report;

async function api(path, method, signal) {
  const response = await fetch(`/profiler/${path}`, {
    method, signal, headers: { Authorization: `Bearer ${token}` },
    cache: 'no-store', mode: 'same-origin', credentials: 'omit', redirect: 'error',
  });
  if (response.ok && path === 'report') {
    const text = await response.text();
    const data = JSON.parse(text);
    return decodeReport(data, text) ? data : null;
  }
  const data = await response.json();
  if (!response.ok) {
    const error = new Error(`HTTP ${response.status} · ${data.error}`);
    error.status = response.status;
    throw error;
  }
  return data;
}

function clearReport() {
  attemptedId = report = root = focus = flatRows = undefined;
  history.length = 0;
  expanded.clear();
  matches.clear();
  paths.clear();
  byId('report').hidden = byId('notice').hidden = byId('retry').hidden = true;
  for (const id of ['recorded', 'notice-body', 'series-error', 'capture-id', 'report-kind', 'coverage',
    'notes', 'bars', 'rows', 'frame', 'cost', 'path', 'thread', 'captured', 'weight', 'matches']) {
    byId(id).replaceChildren();
  }
  byId('path').removeAttribute('title');
  byId('search').value = '';
}

function disconnect(message = '') {
  clearTimeout(timer);
  clearInterval(clock);
  request?.abort();
  request = current = undefined;
  token = byId('token').value = byId('archive').value = '';
  clearReport();
  byId('dashboard').hidden = byId('session').hidden = true;
  byId('controls').hidden = byId('connect').hidden = false;
  byId('login').disabled = byId('token').disabled = byId('archive').disabled = false;
  byId('login-error').textContent = message;
  byId('login').textContent = 'Connect';
  byId('disconnect').textContent = 'Disconnect';
  for (const id of ['live', 'command-error', 'status-error', 'archive-error', 'latest', 'saved', 'elapsed', 'duration']) {
    byId(id).replaceChildren();
  }
  byId('token').focus();
}

function notice(title, message = '', retry = false) {
  byId('notice').hidden = false;
  byId('notice-title').textContent = title;
  byId('notice-body').textContent = message;
  byId('retry').hidden = !retry;
}

// Interpolate only between server observations, never from the browser's wall clock.
function showTiming({ id, state, elapsed_ms, seconds, min_tick_ms }, active) {
  clearInterval(clock);
  byId('timing').hidden = !active;
  byId('progress').hidden = !active || seconds == null;
  if (!active) return;
  const start = performance.now() - elapsed_ms;
  const deadline = seconds == null ? Infinity : seconds * 1000;
  const limit = seconds == null ? 'until Stop' : `/ ${seconds} s`;
  byId('duration').textContent = ` ${limit} · Capture #${id} · Min wall tick ${min_tick_ms} ms`;
  if (seconds != null) byId('progress').max = deadline;
  function update() {
    const ms = state === 'recording' ? Math.min(performance.now() - start, deadline) : elapsed_ms;
    const s = Math.floor(ms / 1000);
    byId('elapsed').textContent = [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60]
      .map(n => String(n).padStart(2, '0')).join(':');
    if (seconds != null) byId('progress').value = ms;
  }
  update();
  if (state === 'recording') clock = setInterval(update, 1000);
}

function showCheckpoints() {
  const { state, saved, report_ms, archive_error } = current;
  byId('archive-error').textContent = archive_error ? `Archive: ${archive_error}` : '';
  byId('checkpoints').hidden = state === 'idle';
  byId('saved').textContent = `Saved: ${count(saved)}`;
  byId('latest').classList.toggle('available', report_ms != null);
  const label = archive_error ? 'In memory only' : state === 'ready' ? 'Report available' : 'Latest snapshot';
  byId('latest').textContent = report_ms == null ? 'No report yet' : `${label} · ${elapsed(report_ms)}`;
}

function showSnapshotButton() {
  const { state, report_ms } = current;
  const snapshot = state === 'recording' || state === 'failed';
  const open = byId('open-report');
  open.hidden = !snapshot || report_ms == null || !byId('retry').hidden || !!report?.complete;
  open.textContent = report ? 'Refresh snapshot' : 'Open snapshot';
  open.disabled = report && report.elapsed_ms >= report_ms;
}

function showStatus(status) {
  if (current?.id !== status.id) clearReport();
  current = status;
  byId('connect').hidden = true;
  byId('dashboard').hidden = byId('session').hidden = false;
  byId('freshness').classList.remove('stale');
  byId('freshness').textContent = `Live · ${new Date().toLocaleTimeString('en-GB')}`;
  byId('status-error').textContent = status.error || '';
  health('live', status.health);
  const { state } = status;
  const active = ['starting', 'recording', 'stopping'].includes(state);
  if (byId('state').dataset.state !== state) {
    byId('state').dataset.state = byId('state').textContent = state;
  }
  showTiming(status, active);
  showCheckpoints();
  byId('settings').hidden = byId('duration-help').hidden = active;
  byId('stop').hidden = !active;
  if (state === 'ready' || report || !byId('retry').hidden) return;
  if (active) notice(`Capture #${status.id}`, state === 'stopping' ? 'Preparing the final report…'
    : 'Open cumulative snapshots every 30 seconds. The final report opens automatically when recording ends.');
  else if (state === 'failed') notice('Capture failed');
  else notice('No capture yet', 'Start a capture to inspect CPU samples and instrumented wall time. Set the minimum wall tick to 0 to include all ticks.');
}

async function refresh(action = 'status') {
  if (!token || (request && action === 'status')) return;
  clearTimeout(timer);
  request?.abort();
  const controller = new AbortController();
  request = controller;
  const deadline = setTimeout(() => controller.abort(), 30000);
  const command = action === 'start' || action === 'stop';
  if (command) {
    byId('start').disabled = byId('stop').disabled = byId('open-report').disabled = byId('retry').disabled = true;
    byId('command-error').textContent = '';
  }
  let operation = action;
  try {
    if (action !== 'report') {
      let path = action;
      if (action === 'start') {
        const seconds = byId('seconds');
        const duration = seconds.value ? `seconds=${seconds.valueAsNumber}&` : '';
        path = `start?${duration}min_tick_ms=${byId('min-tick').valueAsNumber}`;
      }
      const status = await api(path, command ? 'POST' : 'GET', controller.signal);
      if (request !== controller) return;
      showStatus(status);
    }
    const finished = current.state === 'ready' || (current.state === 'failed' && current.report_ms != null);
    if (action === 'report' || (finished && attemptedId !== current.id)) {
      operation = 'report';
      byId('start').disabled = byId('open-report').disabled = byId('retry').disabled = true;
      if (finished) attemptedId = current.id;
      if (!report) notice(`Loading capture #${current.id}…`);
      const result = await api('report', 'GET', controller.signal);
      if (request !== controller) return;
      if (!result) throw new Error('Invalid or oversized profiler report.');
      if (result.id !== current.id) throw new Error('The capture changed while loading. Check the latest status.');
      if (result.complete) attemptedId = current.id;
      showReport(result);
    }
  } catch (error) {
    if (request !== controller) return;
    const message = `${operation}: ${controller.signal.aborted ? 'Request timed out' : error.message}`;
    if (!current || error.status === 401 || error.status === 403) disconnect(message);
    else if (operation === 'report') notice('Report unavailable', message, true);
    else if (command) byId('command-error').textContent = message;
    else {
      clearInterval(clock);
      byId('freshness').classList.add('stale');
      byId('freshness').textContent = 'Status stale';
      byId('status-error').textContent = message;
    }
  } finally {
    clearTimeout(deadline);
    if (request === controller) {
      request = undefined;
      byId('start').disabled = byId('retry').disabled = false;
      byId('stop').disabled = current.state !== 'recording';
      showSnapshotButton();
      if (!document.hidden) timer = setTimeout(refresh, 3000);
    }
  }
}

byId('connect').onsubmit = event => {
  event.preventDefault();
  token = byId('token').value.trim();
  byId('token').value = '';
  if (!token) return disconnect('Enter a profiler token.');
  byId('token').disabled = byId('login').disabled = byId('archive').disabled = true;
  byId('login').textContent = 'Connecting…';
  byId('login-error').textContent = '';
  refresh();
};
byId('disconnect').onclick = () => disconnect();
byId('capture').onsubmit = event => {
  event.preventDefault();
  refresh('start');
};
byId('stop').onclick = () => refresh('stop');
byId('open-report').onclick = byId('retry').onclick = () => refresh('report');
window.addEventListener('pagehide', () => disconnect());
document.addEventListener('visibilitychange', () => {
  if (document.hidden) {
    clearTimeout(timer);
    clearInterval(clock);
  } else refresh();
});

// Check the original UTF-8 envelope, not a reserialization (whitespace,
// escaped labels and numbers can change size). Only large, already parsed
// reports need a scan for the end of the top-level CPU object.
function withinByteLimits(text, hasCpu) {
  const limit = 4 * 1024 * 1024;
  if (text.length <= limit / 3) return true;
  const bytes = s => /[^\x00-\x7f]/.test(s) ? new Blob([s]).size : s.length;
  const total = bytes(text);
  if (total > 2 * limit) return false;
  if (!hasCpu || total <= limit) return true;
  let depth = 0, cpu = false, start = -1;
  for (let i = 0; i < text.length; i++) {
    if (text[i] === '"') {
      const from = i;
      while (text[++i] !== '"') if (text[i] === '\\') i++;
      if (depth === 1) cpu = JSON.parse(text.slice(from, i + 1)) === 'cpu';
    } else if (text[i] === '{' || text[i] === '[') {
      if (depth === 1 && cpu) start = i;
      depth++;
    } else if (text[i] === '}' || text[i] === ']') {
      if (--depth === 1 && start !== -1) return bytes(text.slice(start, i + 1)) <= limit;
    }
  }
  return false;
}

// Both local and live reports can come from an archive. Decode only against
// this snapshot's tables, before matching a previous zoom path by name.
// Replace IDs in place so even a deep recursive path shares the label text.
function decodeReport(data, text) {
  const value = n => Number.isSafeInteger(n) && n >= 0;
  const label = s => typeof s === 'string' && s.length <= 512;
  const dictionary = (names, limit) => Array.isArray(names) && names.length <= limit
    && names.every(name => label(name) && name.length > 0) && new Set(names).size === names.length;
  const index = (id, table) => value(id) && id < table.length;
  if (!value(data?.id) || !value(data.started_unix_ms) || !value(data.elapsed_ms)
    || !value(data.cpu_gap_us) || typeof data.complete !== 'boolean' || !data.health
    || !Number.isFinite(data.health.tps) || (!data.cpu && !data.wall)
    || ('saved' in data && !value(data.saved)) || !withinByteLimits(text, data.cpu != null)) return false;
  if ('options' in data) {
    const opts = data.options;
    if (!value(opts?.min_tick_ms) || opts.min_tick_ms > 60000
      || (opts.seconds != null && (!value(opts.seconds) || opts.seconds < 1 || opts.seconds > 60))) return false;
  }
  for (const name in data.health) {
    const metric = data.health[name];
    if (metric !== null && !Number.isFinite(metric)) return false;
  }
  let frames = 0;
  const threads = new Set();
  for (const key of ['cpu', 'wall']) {
    const series = data[key];
    if (data[`${key}_error`] != null && !label(data[`${key}_error`])) return false;
    if (series == null) continue;
    if (!Array.isArray(series.rows) || !Array.isArray(series.notes)
      || series.notes.length > 64 || !series.notes.every(label)
      || ('unit' in series && !label(series.unit))) return false;
    const indexed = key === 'cpu' && series.encoding === 'indexed-v1';
    if (indexed) {
      if (!dictionary(series.threads, 4095) || !dictionary(series.frames, 73376)) return false;
    } else if ('encoding' in series || 'threads' in series || 'frames' in series) return false;
    for (const name in series) {
      if (name === 'rows' || name === 'notes' || name === 'unit'
        || name === 'encoding' || name === 'threads' || name === 'frames') continue;
      if (series[name] !== null && !value(series[name])) return false;
    }
    for (const row of series.rows) {
      if (!value(row?.weight) || !value(row.calls) || !Array.isArray(row.stack)
        || row.stack.length > 256) return false;
      frames += 1 + row.stack.length;
      if (frames > (indexed ? 73376 : 100000)) return false;
      if (indexed) {
        if (!index(row.thread, series.threads)) return false;
        row.thread = series.threads[row.thread];
        for (let i = 0; i < row.stack.length; i++) {
          const id = row.stack[i];
          if (!index(id, series.frames)) return false;
          row.stack[i] = series.frames[id];
        }
      } else if (!label(row.thread) || !row.stack.every(label)) return false;
      threads.add(row.thread);
      if (threads.size > 4096) return false;
    }
    if (indexed) {
      delete series.encoding;
      delete series.threads;
      delete series.frames;
    }
  }
  return true;
}

byId('archive').onchange = event => {
  const file = event.target.files[0];
  if (!file) return;
  if (file.size > 8 * 1024 * 1024) return disconnect('Report exceeds the 8 MiB limit.');
  byId('token').value = '';
  byId('token').disabled = byId('login').disabled = byId('archive').disabled = true;
  const reader = new FileReader();
  request = reader;
  reader.onerror = () => disconnect('Could not read the local report.');
  reader.onload = () => {
    request = undefined;
    let data;
    try {
      data = JSON.parse(reader.result);
    } catch {
      return disconnect('Expected a decompressed JSON report.');
    }
    if (!decodeReport(data, reader.result)) return disconnect('Invalid or oversized profiler report.');
    byId('connect').hidden = byId('controls').hidden = true;
    byId('dashboard').hidden = byId('session').hidden = false;
    byId('freshness').classList.remove('stale');
    byId('freshness').textContent = 'Local file';
    byId('disconnect').textContent = 'Close report';
    showReport(data);
  };
  reader.readAsText(file);
};

// The same prefix tree drives all views. A weight belongs to the terminal
// frame only. An instrumented span's calls likewise belong to that path,
// unlike samples, which count towards every prefix of the sampled stack.
function node(name, parent) {
  return { name, parent, self: 0, total: 0, calls: 0, children: new Map() };
}

function child(parent, name, weight) {
  let item = parent.children.get(name);
  if (!item) {
    item = node(name, parent);
    parent.children.set(name, item);
  }
  item.total += weight;
  return item;
}

function callTree(rows) {
  const tree = node('All threads', null);
  for (const { thread, stack, weight, calls } of rows) {
    tree.total += weight;
    let item = child(tree, thread, weight);
    for (const name of stack) item = child(item, name, weight);
    item.self += weight;
    item.calls += calls;
  }
  function order(item) {
    item.children = Array.from(item.children.values()).sort((a, b) => b.total - a.total);
    item.children.forEach(order);
  }
  order(tree);
  return tree;
}

function flatten(scope) {
  const frames = new Map();
  const active = new Set();
  function visit(item) {
    if (!item.parent?.parent) return item.children.forEach(visit);
    const { name, self, calls, total } = item;
    let frame = frames.get(name);
    if (!frame) {
      frame = { name, self: 0, total: 0, calls: 0 };
      frames.set(name, frame);
    }
    frame.self += self;
    frame.calls += calls;
    // An outer recursive occurrence already contains every nested weight.
    const outer = !active.has(name);
    if (outer) {
      frame.total += total;
      active.add(name);
    }
    item.children.forEach(visit);
    if (outer) active.delete(name);
  }
  visit(scope);
  return Array.from(frames.values());
}

let source, root, focus, flatRows, view, query, sort, descending;
const history = [], expanded = new Set(), matches = new Set(), paths = new Set();
const isWall = () => source === 'wall';
const seriesName = key => key === 'cpu' ? 'CPU sampling' : 'Instrumented wall';

function amount(value) {
  if (!isWall()) return `${count(value)} ${value === 1 ? 'sample' : 'samples'}`;
  if (value < 1000) return `${count(value)} ns`;
  if (value < 1000000) return `${count(value / 1000)} µs`;
  return `${count(value / 1000000)} ms`;
}

function percent(value, total = focus.total) {
  if (!total) return '—';
  const share = 100 * value / total;
  if (share > 0 && share < .01) return '<0.01%';
  if (share > 99.99 && share < 100) return '>99.99%';
  return `${count(share)}%`;
}

function showReport(result) {
  const preserve = report && result[source] && result.started_unix_ms === report.started_unix_ms;
  report = result;
  byId('notice').hidden = byId('retry').hidden = true;
  byId('report').hidden = false;
  byId('capture-id').textContent = `Capture #${report.id}`;
  const interrupted = current?.state === 'ready' || current?.state === 'failed';
  const unsaved = current?.state === 'failed' && current.archive_error;
  byId('report-kind').textContent = unsaved ? 'Not saved' : report.complete ? 'Final report'
    : interrupted ? 'Interrupted snapshot' : 'Cumulative snapshot';
  byId('report-kind').classList.toggle('partial', !!unsaved || !report.complete);
  const stamp = ms => new Date(ms).toLocaleString('en-GB');
  const start = report.started_unix_ms;
  byId('captured').textContent = `${stamp(start)} – ${stamp(start + report.elapsed_ms)} (local) · ${elapsed(report.elapsed_ms)}`;
  if (!preserve) byId('snapshot').open = false;
  health('recorded', report.health);
  const problems = [];
  if (report.cpu_gap_us > 0) {
    problems.push(`CPU sampling gap: ${count(report.cpu_gap_us)} µs total while restarting the sampler.`);
  }
  for (const key of ['cpu', 'wall']) {
    byId(key).disabled = !report[key];
    const error = report[`${key}_error`];
    if (error || !report[key]) problems.push(`${seriesName(key)}: ${error || 'unavailable'}`);
  }
  byId('series-error').textContent = problems.join(' · ');
  if (preserve) selectSeries(source, true);
  else {
    view = 'flame';
    selectSeries(report.cpu?.rows.length || !report.wall ? 'cpu' : 'wall');
  }
}

function coverage(data) {
  const box = byId('coverage');
  box.replaceChildren();
  function metric(text, limited = false) {
    const label = element('span', text);
    if (limited) label.className = 'limited';
    box.append(label);
  }
  if (isWall()) {
    metric(`${count(data.ticks)} / ${count(data.observed_ticks)} ticks included`);
    metric(`Min tick ${count(data.min_tick_us / 1000)} ms`);
    if (data.ticks) metric(`Ticks ${count(data.first_tick)}–${count(data.last_tick)}`);
    metric(`Dropped ${count(data.dropped_ticks)}`, data.dropped_ticks > 0);
  } else {
    metric(`${count(data.frequency_hz)} Hz`);
    metric(`${count(data.samples)} samples`);
    metric(`${count(data.rows.length)} paths`);
    metric(`Missing frames ${count(data.missing_frames)}`, data.missing_frames > 0);
    metric(`Depth limit ${count(data.depth_limited)}`, data.depth_limited > 0);
    metric(`Shortened names ${count(data.shortened_labels)}`);
    metric(`Excluded ${count(data.excluded)}`, data.excluded > 0);
    if (data.excluded_budget != null) {
      metric(`Budget ${count(data.excluded_budget)}`, data.excluded_budget > 0);
      if (data.excluded_frames != null) {
        for (const reason of ['frames', 'threads', 'bytes']) {
          const omitted = data[`excluded_${reason}`];
          metric(`${reason} ${count(omitted)}`, omitted > 0);
        }
      }
    }
    if (data.excluded_resolution != null) {
      metric(`Resolution ${count(data.excluded_resolution)}`, data.excluded_resolution > 0);
    }
    metric(`Lost ${data.lost == null ? 'unknown' : count(data.lost)}`, data.lost !== 0);
  }
  const withoutFrames = root.children.reduce((sum, thread) => sum + thread.self, 0);
  if (withoutFrames) metric(`${amount(withoutFrames)} without a stack · thread self only`, true);
  byId('meaning').textContent = isWall()
    ? 'Instrumented wall time. Self includes work outside measured child spans. Calls count measured spans, not samples.'
    : 'Sampled CPU stacks. Counts are samples, not calls or elapsed time. The wall tick threshold does not filter CPU.';
  byId('notes').replaceChildren(...data.notes.map(note => element('li', note)));
}

function selectSeries(key, preserve = false) {
  byId('rows').replaceChildren();
  byId('bars').replaceChildren();
  source = key;
  byId('report').dataset.source = key;
  const data = report[key];
  for (const id of ['cpu', 'wall']) byId(id).setAttribute('aria-pressed', !!data && id === key);
  byId('explorer').hidden = !data;
  if (!data) {
    for (const id of ['coverage', 'meaning', 'notes']) byId(id).replaceChildren();
    return;
  }
  root = callTree(data.rows);
  coverage(data);
  byId('thread').replaceChildren(new Option('All threads', '-1'));
  root.children.forEach((thread, index) => {
    byId('thread').add(new Option(`${thread.name} · ${percent(thread.total, root.total)}`, index));
  });
  if (preserve) {
    // Cumulative weights reorder siblings, so match the old zoom path by name.
    const trail = [];
    for (let p = focus; p.parent; p = p.parent) trail.push(p);
    let item = root, length = 0;
    for (const previous of trail.reverse()) {
      const child = item.children.find(next => next.name === previous.name);
      if (!child) break;
      if (history[length] === previous.parent) history[length++] = item;
      item = child;
    }
    history.length = length;
    byId('thread').value = root.children.indexOf(history[0] || item);
    setFocus(item);
    return;
  }
  byId('search').value = '';
  sort = 'self';
  descending = true;
  resetFocus();
}

function resetFocus() {
  history.length = 0;
  setFocus(root.children[byId('thread').value] || root);
}

function setFocus(item) {
  focus = item;
  flatRows = undefined;
  const path = [];
  for (let p = item; p; p = p.parent) path.push(p.name);
  byId('path').title = byId('path').textContent = path.reverse().join(' › ');
  byId('weight').textContent = `${amount(item.total)} · ${percent(item.total, root.total)} of series`;
  byId('back').disabled = byId('reset').disabled = !history.length;
  search();
}

function zoom(item) {
  if (item !== focus) history.push(focus);
  view = 'flame';
  setFocus(item);
}

function search() {
  query = byId('search').value.trim().toLowerCase();
  matches.clear();
  paths.clear();
  expanded.clear();
  function find(item) {
    let covered = 0;
    for (const child of item.children) {
      covered += find(child);
      if (paths.has(child)) expanded.add(item);
    }
    if (item.parent?.parent && item.name.toLowerCase().includes(query)) {
      matches.add(item);
      covered = item.total;
    }
    if (matches.has(item) || expanded.has(item)) paths.add(item);
    return covered;
  }
  if (query) {
    const covered = find(focus);
    byId('matches').textContent = `${count(matches.size)} matching paths · ${percent(covered)} covered`;
  } else {
    byId('matches').textContent = '';
    expanded.add(focus);
  }
  render();
}

for (const id of ['cpu', 'wall']) byId(id).onclick = () => {
  if (source !== id) selectSeries(id);
};
for (const id of ['flame', 'tree', 'flat']) byId(id).onclick = () => {
  view = id;
  render();
};
byId('thread').onchange = resetFocus;
byId('search').oninput = search;
byId('back').onclick = () => setFocus(history.pop());
byId('reset').onclick = resetFocus;

function render() {
  for (const id of ['flame', 'tree', 'flat']) byId(id).setAttribute('aria-pressed', id === view);
  const empty = !root.children.length || (view === 'flame' && !focus.total);
  byId('graph').hidden = empty || view !== 'flame';
  byId('list').hidden = empty || view === 'flame';
  byId('empty').textContent = empty ? `No ${isWall() ? 'wall time' : 'CPU samples'} in this selection.` : '';
  if (empty) return;
  if (view === 'flame') drawGraph();
  else showTable();
}

// Every rectangle uses the same linear scale. Leave the parent's own time
// uncovered instead of stretching its children into that space.
const warm = ['#ffac70', '#f58d79', '#ffcb82', '#df8891', '#f4b793', '#ed9871'];
const cool = ['#67d6ba', '#8dc2e8', '#75cddc', '#9bd8bd', '#74b6cd', '#a0ddde'];
const targets = new WeakMap();
const bars = byId('bars');
let graphWidth;

function svg(tag, attrs) {
  const item = document.createElementNS(bars.namespaceURI, tag);
  for (const key in attrs) item.setAttribute(key, attrs[key]);
  return item;
}

function inspect(item) {
  byId('frame').textContent = item.name;
  const calls = isWall() && item.parent?.parent ? ` · ${count(item.calls)} calls` : '';
  byId('cost').textContent = `Total ${amount(item.total)} (${percent(item.total)}) · Self ${amount(item.self)} (${percent(item.self)})${calls}`;
}

function drawGraph() {
  const width = bars.clientWidth;
  graphWidth = width;
  const step = 22;
  let height = 0;
  let nearestMatch = Infinity;
  const group = svg('g', {});
  const palette = isWall() ? cool : warm;
  function draw(item, offset, level) {
    const size = width * item.total / focus.total;
    if (size < .5) return;
    const depth = (level + 1) * step;
    height = Math.max(height, depth);
    const box = svg('svg', { x: width * offset / focus.total, y: -depth, width: size, height: step });
    targets.set(box, item);
    let hash = 0;
    for (let i = 0; i < item.name.length; i++) hash = (31 * hash + item.name.charCodeAt(i)) >>> 0;
    if (matches.has(item)) nearestMatch = Math.min(nearestMatch, depth);
    else if (query) box.classList.add('dim');
    const fill = matches.has(item) ? '#ffe390' : palette[hash % palette.length];
    const title = svg('title', {});
    title.textContent = item.name;
    box.append(title, svg('rect', { width: '100%', height: step, fill }));
    if (size > 23) {
      const label = svg('text', { x: 5, y: 15 });
      const chars = Math.floor((size - 8) / 7.3);
      label.textContent = item.name.length <= chars ? item.name : `${item.name.slice(0, chars - 1)}…`;
      box.append(label);
    }
    group.append(box);
    for (const child of item.children) {
      draw(child, offset, level + 1);
      offset += child.total;
    }
  }
  if (focus === root) {
    let offset = 0;
    for (const thread of root.children) {
      draw(thread, offset, 0);
      offset += thread.total;
    }
  } else draw(focus, 0, 0);
  group.setAttribute('transform', `translate(0 ${height})`);
  bars.setAttribute('height', height);
  bars.replaceChildren(group);
  const plot = byId('plot');
  plot.scrollTop = nearestMatch < Infinity ? height - nearestMatch - plot.clientHeight / 2 : height;
  inspect(focus);
}

bars.onmouseover = event => inspect(targets.get(event.target.closest('svg')) || focus);
bars.onmouseleave = () => inspect(focus);
bars.onclick = event => {
  const item = targets.get(event.target.closest('svg'));
  if (item && item !== focus) zoom(item);
};
new ResizeObserver(() => {
  if (focus && bars.clientWidth && bars.clientWidth !== graphWidth) drawGraph();
}).observe(bars);

const pageSize = 150;
let limit;
function showTable() {
  const flat = view === 'flat';
  byId('list-help').textContent = flat
    ? 'Sort by column. Percentages use the current focus. Total counts each frame once per path, even in recursion. Self excludes children.'
    : 'Expand a branch by name. Use ↗ to focus it in the flame graph. Percentages are relative to the current focus.';
  const columns = byId('columns');
  columns.replaceChildren();
  for (const key of isWall() ? ['name', 'self', 'total', 'calls'] : ['name', 'self', 'total']) {
    const label = key === 'name' ? 'Frame' : key[0].toUpperCase() + key.slice(1);
    const heading = element('th');
    if (flat) {
      const active = sort === key;
      const button = element('button', label + (active ? descending ? ' ↓' : ' ↑' : ''));
      if (active) heading.setAttribute('aria-sort', descending ? 'descending' : 'ascending');
      button.onclick = () => {
        const index = heading.cellIndex;
        descending = active ? !descending : key !== 'name';
        sort = key;
        showTable();
        columns.children[index].firstChild.focus();
      };
      heading.append(button);
    } else heading.textContent = label;
    columns.append(heading);
  }
  if (flat) {
    flatRows ??= flatten(focus);
    flatRows.sort((a, b) => {
      const cmp = sort === 'name' ? a.name.localeCompare(b.name) : a[sort] - b[sort];
      return (descending ? -cmp : cmp) || b.total - a.total || a.name.localeCompare(b.name);
    });
  }
  byId('scroll').scrollTop = 0;
  limit = pageSize;
  renderRows();
}

function functionCell(item, depth) {
  const frame = element('div');
  frame.className = 'function';
  const tree = view === 'tree';
  const branch = tree && item.children.some(child => !query || paths.has(child));
  if (tree) {
    const zoomButton = element('button', '↗');
    zoomButton.className = 'zoom';
    zoomButton.title = `Focus ${item.name} in flame graph`;
    zoomButton.setAttribute('aria-label', zoomButton.title);
    zoomButton.onclick = () => zoom(item);
    frame.append(zoomButton, '  '.repeat(depth));
  }
  const label = element(branch ? 'button' : 'span');
  label.className = 'name';
  if (branch) {
    label.setAttribute('aria-expanded', expanded.has(item));
    label.append(expanded.has(item) ? '▾ ' : '▸ ');
    label.onclick = () => {
      const index = label.closest('tr').sectionRowIndex;
      if (expanded.has(item)) expanded.delete(item);
      else expanded.add(item);
      renderRows();
      byId('rows').rows[index].querySelector('.name').focus({ preventScroll: true });
    };
  }
  if (query && (!tree || matches.has(item))) label.append(element('mark', item.name));
  else label.append(item.name);
  frame.append(label);
  return frame;
}

function renderRows() {
  const rows = document.createDocumentFragment();
  let shown = 0;
  function add(item, depth) {
    if (shown++ === limit) return true;
    const row = element('tr');
    row.insertCell().append(functionCell(item, depth));
    for (const cost of [item.self, item.total]) {
      const share = element('span', percent(cost));
      share.className = 'share';
      row.insertCell().append(isWall() ? amount(cost) : count(cost), share);
    }
    if (isWall()) row.insertCell().textContent = item.parent === root ? '—' : count(item.calls);
    rows.append(row);
    return false;
  }
  function visit(item, depth) {
    if (query && !paths.has(item)) return false;
    if (add(item, depth)) return true;
    return expanded.has(item) && item.children.some(child => visit(child, depth + 1));
  }
  let more;
  if (view === 'flat') more = flatRows.some(item => (!query || item.name.toLowerCase().includes(query)) && add(item, 0));
  else if (focus === root) more = root.children.some(item => visit(item, 0));
  else more = visit(focus, 0);
  byId('more').hidden = !more;
  byId('rows').replaceChildren(rows);
  byId('empty').textContent = shown ? '' : query ? 'No matching frames.' : 'No named frames in this selection.';
}

byId('more').onclick = () => {
  limit += pageSize;
  renderRows();
};
