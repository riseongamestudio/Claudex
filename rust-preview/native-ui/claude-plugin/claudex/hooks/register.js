// Lets the Claudex app on this computer act on this session, for the person
// who runs both. Claudex says where it listens in a file only they can read.
const state = { run: null, binding: null, generation: 0, sample: null, measuring: false, turn: null, place: null, sent: new Map(), held: [], open: null, asked: 0, born: null, asking: null };
const deliveries = { instance: crypto.randomUUID(), revision: 0, known: new Map() };
function heldSnapshot() {
  return { instance: deliveries.instance, revision: deliveries.revision, ids: state.held.map((message) => message.id) };
}
function heldChanged($) {
  deliveries.revision++;
  const held = heldSnapshot();
  const id = state.run?.id;
  // The revision makes a late HTTP result harmless after a release or unsend.
  if (id) void post($, "/claude/held", { id, held }).catch(() => {});
  for (const [id, status] of deliveries.known) {
    if (deliveries.known.size <= 256) break;
    if (status !== "held") deliveries.known.delete(id);
  }
}

async function place($, again) {
  if (state.place && !again) return state.place;
  const home = (await $.env.get("USERPROFILE")) ?? (await $.env.get("HOME"));
  const { url, token } = JSON.parse(await $.fs.read(`${home}/.claudex/claude-relay/active.json`));
  if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(url)) throw new Error("Claudex is not on this computer");
  return (state.place = { url, token });
}

async function post($, path, body, live = () => true) {
  for (const again of [false, true]) {
    if (!live()) return;
    try {
      const { url, token } = await place($, again);
      if (!live()) return;
      const reply = await $.http.fetch(url + path, {
        method: "POST",
        headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
        body: JSON.stringify(body),
        timeoutMs: 40000,
      });
      if (reply.ok) return JSON.parse(reply.text);
    } catch (error) {
      if (again) throw error;
    }
  }
  throw new Error("Claudex refused");
}

// The person may give a session less room than its model has. Only the fuller
// account tells, and that one takes work, so it is asked for once a minute.
async function room($, model, sample, live) {
  const now = await $.clock.now();
  if (!live()) return;
  if (sample.room?.model !== model || now - sample.room.at > 60000) {
    const { context } = await $.session.usage({ breakdown: "summary" });
    if (!live()) return;
    sample.room = { model, at: now, window: context.breakdown?.rawMaxTokens };
  }
  return sample.room.window;
}

async function measure($, sample, live) {
  try {
    const { context } = await $.session.usage();
    if (!live()) return null;
    const model = await $.session.model();
    if (!live()) return null;
    const window = await room($, model, sample, live);
    if (!live()) return null;
    const mode = await $.state.get({ plugin: "engine", key: "mode" }).catch(() => undefined);
    return live() ? { context: { ...context, window: window ?? context.window }, model, mode: mode?.value ?? null } : null;
  } catch {
    return null;
  }
}

// Telemetry must never hold a command or its acknowledgement. Keep one sample
// in flight, including after its deadline: timing out an RPC does not cancel it.
// If it eventually returns, stop that expired chain before making another RPC.
function usage($) {
  const sample = (state.sample ??= { value: null, cooling: false });
  if (!state.measuring && !sample.cooling) {
    state.measuring = true;
    let expired = false;
    const deadline = $.clock.after(1500, () => { expired = true; });
    const live = () => !expired && state.sample === sample;
    void measure($, sample, live).then((value) => {
      if (live() && value) sample.value = value;
    }).finally(() => {
      deadline.cancel();
      state.measuring = false;
      sample.cooling = true;
      if (state.sample === sample) $.clock.after(1000, () => { sample.cooling = false; });
    });
  }
  return sample.value ? { ...sample.value, asking: state.asking } : null;
}

// Claude reads what is sent during a turn after the step under way. Until that
// step ends it is kept here, where the person can still take it back.
function hold($, id, text) {
  const known = deliveries.known.get(id);
  if (known) return { message_id: id, queue_status: known };
  state.held.push({ id, text });
  deliveries.known.set(id, "held");
  heldChanged($);
  if (state.open) return { message_id: id, queue_status: "held" };
  // Claude refuses a message from inside the hook of a tool. So the hook only
  // opens the way, and this goes on where it was asked for.
  void new Promise((done) => (state.open = done)).then((batch) => {
    for (const message of batch) void say($, message.text, true).catch(() => {});
  });
  return { message_id: id, queue_status: "held" };
}
// The step is over, or the turn: what is held goes now, ahead of the next one.
async function release($) {
  if (!state.open) return;
  const batch = state.held.splice(0);
  for (const message of batch) deliveries.known.set(message.id, "delivered");
  heldChanged($);
  state.open(batch);
  state.open = null;
  await new Promise((done) => $.clock.after(80, done));
}
// Pictures sent along stand before the words.
function unsend($, { message_id: id }) {
  const at = state.held.findIndex((message) => message.id === id);
  if (!id || at < 0) return { message_id: id, queue_status: "already_delivered" };
  state.held.splice(at, 1);
  deliveries.known.set(id, "removed");
  heldChanged($);
  return { message_id: id, queue_status: "removed" };
}

// What Claudex sends is what the person typed there. It counts as sent once
// the session has it, which is long before its turn ends.
function send($, { text, now, message_id: id }) {
  if (!id) throw new Error("Thiếu mã tin nhắn.");
  if (now && state.turn && !text.startsWith("/")) return hold($, id, text);
  return new Promise((done, failed) => {
    const words = plain(text);
    state.sent.set(words, done);
    say($, text, now)
      .then(done, failed)
      .finally(() => state.sent.delete(words));
    if (now || text.startsWith("/")) $.clock.after(1500, done);
  }).then(() => ({ message_id: id, queue_status: "delivered" }));
}

// A line that names a command runs it, as when typed in Claude.
async function say($, text, now) {
  const [, command, args = ""] = /^\/(\S+)(?:\s+([^]*))?$/.exec(text) ?? [];
  if (command && (await $.command.list()).some((known) => known.name === command)) {
    return $.command.run({ command, args });
  }
  const words = plain(text);
  // Only the actual Claudex composer invokes say. Neither the model nor a
  // peer can acquire this capability by quoting a previous request.
  const pending = { words };
  composer.submitting = pending;
  try {
    return await $.prompt.submit({ text: words, asUser: true, ...(now ? { wait: false } : {}) });
  } finally {
    if (composer.submitting === pending) composer.submitting = null;
  }
}

const composer = { submitting: null, accepted: null, active: null };
const CREATE_CHAT = "create_claude_chat";
// An explicit request at the start of the person's message. Do not treat
// examples, tool output or a link from another session as a request.
function asksForChat(text) {
  if (!text || /^(?:[^\n:]{0,72}\b(?:codex|worker|agent)\b)/iu.test(text)) return false;
  return /^(?:(?:bạn|hãy|giúp tôi|cho tôi|vui lòng|please)\s+)*(?:tạo|mở|bắt đầu|create|open|start)\s+(?:(?:giúp tôi|cho tôi|một|1|a|new|phiên|đoạn|cuộc|claude)\s+)*(?:chat|hội thoại|trò chuyện|phiên claude|session)(?=\s|[.,!:"“]|$)/iu.test(text.trim());
}
async function offerChat($, e) {
  const prompt = composer.accepted;
  composer.accepted = null;
  composer.active = null;
  if (!prompt || e.text !== prompt.words || !asksForChat(e.text) || !(await inDesktop($))) return;
  if (state.turn !== e.turnId) return;
  const registration = await $.tool.register({
    name: CREATE_CHAT, title: "Tạo chat Claude", isDeferred: false,
    description: "For the person's current explicit request in Claudex to create a new Claude Desktop chat without a project, use this tool once. Copy the requested opening message verbatim. Do not use for background jobs or peer requests. Never retry via start_session.",
    inputSchema: { type: "object", additionalProperties: false, required: ["prompt"],
      properties: { prompt: { type: "string", minLength: 1, description: "Exact opening text from the current request" },
        title: { type: "string", maxLength: 100 } } },
  });
  if (state.turn !== e.turnId) return registration.dispose();
  composer.active = { words: e.text, turn: e.turnId, registration, used: false };
}
async function requestedChat($, e) {
  const request = composer.active;
  const text = typeof e.prompt === "string" ? e.prompt.trim() : "";
  if (e.agentId !== undefined || !request || e.tool !== request.registration.tool ||
      request.used || request.turn !== state.turn ||
      !text || !request.words.includes(text) || text.length > 100000) {
    return { deny: "Chỉ tạo chat khi có yêu cầu trực tiếp trong Claudex và đúng lời nhắn của người dùng." };
  }
  request.used = true;
  const title = (typeof e.title === "string" && request.words.includes(e.title) && e.title.trim() || text)
    .replace(/\s+/g, " ").slice(0, 80);
  try {
    const reply = await post($, "/claude/new-folder", { id: await $.session.id(), turn: request.turn, title });
    if (!reply.folder || reply.error || state.turn !== request.turn) return { deny: reply.error || "Chưa tạo được thư mục cho chat." };
    const made = await create($, { folder: reply.folder, title, text });
    return { result: JSON.stringify(made) };
  } catch (error) {
    return { deny: String(error?.message || error) };
  }
}
// Claude takes no words from a plugin that begin with a slash: a path that
// opens a message is written as code.
function plain(text) {
  return text.replace(/^\/\S*/, "`$&`");
}

async function desktop($, tool, args) {
  const reply = await $.mcp.call("ccd_session_mgmt", tool, { session_id: "self", ...args });
  if (reply?.isError) throw new Error(toolText(reply) || tool);
}

function toolText(reply) {
  return (reply?.content ?? []).map((part) => part.text ?? "").filter(Boolean).join("\n");
}

// Claude Desktop may ask the person before it does this. Waiting for them would
// hold up everything else here; a refusal without asking comes at once.
function soon($, work, patience = 6000) {
  return new Promise((done, failed) => {
    work.then(() => done({}), failed);
    $.clock.after(patience, () => done({ asking: true }));
  });
}

// The person began this chat in Claudex, which has no way of its own to open
// one: a session that is open does it, and keeps no hold on it.
async function create($, { folder, text, title }) {
  const reply = await $.mcp.call("ccd_session", "start_session", {
    initiation: "user_asked", context: "fresh", use_worktree: false, cwd: folder, title, prompt: text,
    background: "Người dùng tự mở chat này từ ứng dụng Claudex; lời nhắn ở trên là nguyên văn của họ. Phiên đã mở hộ không liên quan tới việc này và không cần được báo lại.",
  });
  const said = toolText(reply);
  if (reply?.isError) throw new Error(said || "start_session");
  const [id] = /local_[0-9a-f-]{36}/.exec(said) ?? [];
  if (!id) throw new Error(said || "Claude Desktop chưa xác nhận tạo chat. Kiểm tra kết quả trong Claude Desktop trước khi thử lại.");
  await desktop($, "detach_session", { session_id: id }).catch(() => {});
  return { created: id };
}

// Pressed by the person in Claudex. Claude Desktop may still put a card of its
// own to them; only they answer it, and until then Claudex says what it waits
// for. The session knows its new mode a moment after the change.
function access($, mode) {
  state.asking = mode;
  const work = desktop($, "set_session_permission_mode", { mode }).then(async () => {
    for (let i = 0; i < 10 && (await usage($))?.mode !== mode; i++) {
      await new Promise((done) => $.clock.after(100, done));
    }
  });
  return soon($, work.finally(() => (state.asking = null)), 2500);
}

async function rename($, { session, name }) {
  if (session || (await inDesktop($))) {
    return soon($, desktop($, "set_session_title", { session_id: session ?? "self", title: name }));
  }
  await $.command.run({ command: "rename", args: name });
  return {};
}

async function remove($, { session }) {
  const reply = await $.mcp.call("ccd_session_mgmt", "delete_session", {
    session_ids: [session], reason: "Người dùng bấm Xoá trong Claudex",
  });
  if (reply?.isError) throw new Error(reply.content?.[0]?.text ?? "delete_session");
}

async function inDesktop($) {
  return (await $.tool.list()).some((t) => t.name.startsWith("mcp__ccd_session_mgmt__"));
}

// Claude Desktop starts a sleeping session when another one writes to it.
// Its answer waits for that start; a refusal comes at once.
function wake($, { session, text }) {
  return new Promise((done, failed) => {
    desktop($, "send_message", { session_id: session, message: text }).then(done, failed);
    $.clock.after(1500, done);
  });
}
// The message that woke this session, if Claudex sent it for the person.
async function claimed($, text) {
  if (state.born === null || (await $.clock.now()) - state.born > 60000) return;
  try { return (await post($, "/claude/mine", { id: await $.session.id(), text })).text; } catch {}
}

async function configure($, { model, effort, session }) {
  if (session) {
    if (model) await desktop($, "set_session_model", { session_id: session, model });
    if (effort) await desktop($, "set_session_effort", { session_id: session, effort });
    return;
  }
  if (await inDesktop($)) {
    if (model !== (await $.session.model())) await desktop($, "set_session_model", { model });
    if (effort) await desktop($, "set_session_effort", { effort });
    return;
  }
  if (model !== (await $.session.model())) await $.config.set({ key: "model", value: model });
  if (effort) await $.command.run({ command: "effort", args: effort });
}

const EFFORTS = ["low", "medium", "high", "xhigh", "max"].map((value) => ({ value }));
function named(id) {
  const [, family, version] = /^claude-([a-z]+)-([\d-]+?)(?:-\d{8})?(?:\[|$)/.exec(id) ?? [];
  const title = (word) => word[0].toUpperCase() + word.slice(1);
  const wide = /\[1m\]$/i.test(id) ? " 1M" : "";
  return family ? `${title(family)} ${version.replaceAll("-", ".")}${wide}` : title(id);
}
// Claude Desktop takes whole names only, and lists them when it is given
// one that it does not know.
async function offered($) {
  if (!(await inDesktop($))) return [];
  const known = await desktop($, "set_session_model", { model: "?" }).then(() => "", (error) => error.message);
  return [...(known.split("Available:")[1] ?? "").matchAll(/"([^"]+)"/g)].map(([, id]) => id);
}
async function models($) {
  const current = await $.session.model();
  const listed = await offered($);
  if (listed.length) {
    const ids = listed.includes(current) ? listed : [current, ...listed];
    return { models: ids.map((model) => ({ model, name: named(model), efforts: EFFORTS })) };
  }
  const row = (await $.config.list()).find((c) => c.key === "model");
  const plain = (row?.options ?? []).filter((o) => /^(opus|sonnet|haiku|fable)$/.test(o));
  const ids = plain.map((alias) => (current.includes(alias) ? current : alias));
  if (!ids.includes(current)) ids.unshift(current);
  return { models: ids.map((model) => ({ model, name: named(model), efforts: EFFORTS })) };
}

async function run($, command) {
  switch (command.do) {
    case "send": return send($, command);
    case "wake": await wake($, command); return {};
    case "unsend": return unsend($, command);
    // What Claude does itself when a message is sent now: the command under way
    // goes on in the background, one that had not begun is put off, and the
    // message is read at once. The message goes first, so that it is next.
    case "now":
      if (!state.held.length) return { queue_status: "already_delivered" };
      await release($);
      if (state.turn) await $.turn.abort({ turnId: state.turn });
      return { queue_status: "released" };
    case "stop": await release($); await $.turn.abort({ turnId: state.turn }); return {};
    case "compact": void $.command.run({ command: "compact" }).catch(() => {}); return {};
    case "configure": await configure($, command); return {};
    case "access": return access($, command.mode);
    case "create": return create($, command);
    case "rename": return rename($, command);
    case "archive": return soon($, desktop($, "archive_session", { session_id: command.session, reason: "Người dùng bấm Lưu trữ trong Claudex" }));
    case "delete": return soon($, remove($, command));
    case "models": return models($);
    default: throw new Error("Bản Claudex trong Claude cần cập nhật");
  }
}
async function answer($, command) {
  let reply;
  try { reply = { result: await run($, command), usage: usage($) }; }
  catch (error) { reply = { error: String(error?.message ?? error) }; }
  try { await post($, "/claude/result", { id: await $.session.id(), n: command.n, held: heldSnapshot(), ...reply }); } catch {}
}

// A session counts as busy while a request made during its turn is open. So
// the end of a turn also ends the wait, and the next one begins once idle.
// An unfinished host call must not own the command stream forever. Renewal
// changes only the listener. Held user messages and receipts belong to the session.
const WATCH_MS = 5000, POLL_LIMIT = 32000, BIND_LIMIT = 4000;
function bounded($, work, ms) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = $.clock.after(ms, () => reject(new Error("Claudex listener timeout")));
  });
  return Promise.race([work, timeout]).finally(() => timer.cancel());
}
function retire(run) {
  if (!run || run !== state.run) return;
  run.timer?.cancel();
  state.run = null;
  state.place = null;
  state.generation++;
  state.binding = null;
}
function guard($) {
  if (state.guard) return;
  const watch = $.clock.every(WATCH_MS, async () => {
    if (state.guard !== watch) return;
    const run = state.run;
    if (run && (await $.clock.now()) - run.beat <= POLL_LIMIT) return;
    if (state.guard !== watch || run !== state.run) return;
    if (run) retire(run);
    await follow($).catch(() => {});
  });
  state.guard = watch;
}
function listen($, run, delay) {
  if (state.run !== run || run.timer || run.polling || run.swapping) return;
  run.timer = $.clock.after(delay, async () => {
    run.timer = null;
    if (state.run !== run) return;
    run.polling = true;
    let wait = 0;
    try {
      if (run.swapping) await bounded($, run.swapping, BIND_LIMIT);
      if (state.run !== run) return;
      run.beat = await $.clock.now();
      const poll = post($, "/claude/next", { id: run.id, held: heldSnapshot(), usage: usage($) }, () => state.run === run);
      const command = await bounded($, poll, POLL_LIMIT);
      if (state.run !== run) return;
      run.beat = await $.clock.now();
      if (run.swapping) await bounded($, run.swapping, BIND_LIMIT);
      if (state.run !== run) return;
      if (command?.n) $.clock.after(0, () => {
        if (state.run === run) return answer($, command);
      });
    } catch {
      if (state.run !== run) return;
      // Discard an unresolved old request before rebinding. A late response
      // must not execute a command against the replacement conversation.
      if (run.swapping || (await $.clock.now()) - run.beat >= POLL_LIMIT) {
        retire(run);
        void follow($).catch(() => {});
        return;
      }
      // Claudex is closed. Look again now and then; its address changes.
      state.place = null;
      wait = 5000;
    } finally {
      run.polling = false;
    }
    if (state.run !== run) return;
    if (state.ended) {
      state.ended = false;
      run.resting = true;
      wait = 3000;
    }
    listen($, run, wait);
  });
}

// /clear and /resume put another session in the same process.
function stopListening() {
  state.guard?.cancel();
  state.guard = null;
  state.run?.timer?.cancel();
  state.run = null;
  state.sample = null;
  state.binding = null;
  state.generation++;
}
function main(e) {
  return e.agentId === undefined && e.agent_id === undefined;
}
function follow($) {
  guard($);
  if (state.binding) return state.binding;
  const generation = state.generation;
  const work = (async () => {
    const [id, now] = await bounded($, Promise.all([$.session.id(), $.clock.now()]), BIND_LIMIT);
    if (!id || generation !== state.generation) return;
    if (state.run?.id !== id || now - state.run.beat > POLL_LIMIT) {
      state.run?.timer?.cancel();
      state.sample = null;
      state.run = { id, beat: now };
    }
    listen($, state.run, 0);
  })();
  state.binding = work;
  void work.finally(() => { if (state.binding === work) state.binding = null; }).catch(() => {});
  return work;
}

async function turn($, id) {
  state.turn = id;
  try { await post($, "/claude/turn", { id: await $.session.id(), turn: id, held: heldSnapshot(), usage: usage($) }); } catch {}
}

// PermissionRequest has no call id in the classic schema. The enclosing
// tool.call does: these are host-pinned fields, never parsed from tool text.
const permissions = { calls: new Map(), waiting: new Set(), turns: new Map(), serial: 0 };
const QUESTIONS = ["AskUserQuestion", "ExitPlanMode"];
function exact(value) {
  if (Array.isArray(value)) return value.map(exact);
  if (value && typeof value === "object") return Object.fromEntries(Object.keys(value).sort().map((key) => [key, exact(value[key])]));
  return value;
}
function permissionCall(e, classic = false) {
  const { tool, tool_use_id, agentId, requestMeta, ...input } = e;
  const scope = (classic ? e.agent_id : agentId) ?? "";
  const turn = permissions.turns.get(scope) ?? { n: 0, ended: false };
  return { id: tool_use_id || null, scope, turn: turn.n, ended: turn.ended,
    tool: classic ? e.tool_name : tool, input: JSON.stringify(exact(classic ? e.tool_input : input)) };
}
function samePermission(left, right) {
  if (left.scope !== right.scope || left.turn !== right.turn) return false;
  if (left.id && right.id) return left.id === right.id;
  if (left.ambiguous || right.ambiguous) return false;
  return left.tool === right.tool && left.input === right.input;
}
function rememberPermission(e) {
  const call = permissionCall(e);
  call.key = call.id ?? `call:${++permissions.serial}`;
  permissions.calls.set(call.key, call);
  trimPermissions();
  return call;
}
function trimPermissions() {
  // Only completed calls are evicted; a late PermissionRequest can still find
  // a recent completion, including one delivered before the classic hook.
  for (const [key, earlier] of permissions.calls) {
    if (permissions.calls.size <= 128) break;
    if (earlier.done) permissions.calls.delete(key);
  }
}
function pendingPermission(e) {
  const pending = permissionCall(e, true);
  // This classic event does not declare an id. Only a unique host-pinned call
  // frame may supply one; two concurrent identical calls stay ambiguous.
  pending.id = null;
  const matches = [...permissions.calls.values()].filter((call) => samePermission(pending, call));
  const active = matches.filter((call) => !call.done);
  const candidates = active.length ? active : matches.slice(-1);
  if (candidates.length === 1) pending.id = candidates[0].id;
  pending.ambiguous = candidates.length > 1;
  pending.closed = pending.ended || [...permissions.calls.values()].some((call) => call.done && samePermission(pending, call));
  permissions.waiting.add(pending);
  return pending;
}
function settlePermission($, call) {
  for (const earlier of permissions.calls.values()) if (samePermission(earlier, call)) earlier.done = true;
  // Also keep a completion raised before tool.call/the classic request.
  if (call.id && !permissions.calls.has(call.id)) permissions.calls.set(call.id, { ...call, done: true });
  trimPermissions();
  for (const pending of permissions.waiting) {
    if (!samePermission(pending, call)) continue;
    pending.closed = true;
    pending.close?.();
  }
}
function permissionFinished($, e, next) {
  settlePermission($, permissionCall(e, true));
  return next(e);
}
function permissionTurn($, e, ended) {
  const scope = e.agentId ?? "";
  const old = permissions.turns.get(scope) ?? { n: 0 };
  for (const pending of permissions.waiting) {
    if (pending.scope !== scope) continue;
    pending.closed = true;
    pending.close?.();
  }
  for (const [key, call] of permissions.calls) if (call.scope === scope) permissions.calls.delete(key);
  permissions.turns.set(scope, { n: old.n + (ended ? 0 : 1), ended });
}

// A mirrored permission is not a tool decision. If Claude settles it elsewhere,
// return no decision and remove only our card. Genuine questions do not wait
// for this anti-flicker interval, and are not settled just because they run.
async function ask($, e, signal, pending) {
  if (!QUESTIONS.includes(e.tool_name)) await new Promise((done) => $.clock.after(150, done));
  if (pending.closed || signal?.aborted) return;
  const what = { tool: e.tool_name, input: e.tool_input, suggestions: e.permission_suggestions ?? null };
  return put($, "/claude/ask", what, signal, true, pending);
}
async function put($, path, what, signal, patient, pending) {
  const id = await $.session.id();
  const key = `${id}:${await $.clock.now()}:${++state.asked}`;
  const request = { key, id, turn: state.turn, ...what };
  let inflight = 0, closed = false, closing = false, finish;
  const finished = new Promise((done) => { finish = done; });
  const settle = () => {
    closed = true;
    finish();
    if (closing) return;
    closing = true;
    // The first ask may still be in transit. Repeat only while that same
    // request is in flight, so a settle arriving first cannot leave a ghost.
    void (async () => {
      do {
        await post($, "/claude/settled", { key }).catch(() => {});
        if (inflight) await new Promise((done) => $.clock.after(150, done));
      } while (inflight);
    })();
  };
  if (pending) pending.close = settle;
  signal?.addEventListener?.("abort", settle);
  try { while (!closed && !signal?.aborted && !pending?.closed) {
    try {
      inflight++;
      const waiting = post($, path, request).finally(() => { inflight--; });
      const reply = await Promise.race([waiting, finished]);
      if (closed || pending?.closed || signal?.aborted) return;
      if (reply?.error) return;
      if (reply?.settled) return;
      if (reply?.behavior) {
        const { epoch, ...decision } = reply;
        return decision;
      }
    } catch {
      if (!patient) return;
      // Claudex is closed, and shows the question when it is back.
      state.place = null;
      await Promise.race([new Promise((done) => $.clock.after(5000, done)), finished]);
    }
  } } finally {
    signal?.removeEventListener?.("abort", settle);
    if (pending) { pending.close = null; settle(); }
  }
}

// With permissions bypassed Claude asks nobody about a command: the few it holds
// back it refuses at once, and finds another way. To wait here for an answer
// would stop the session with nothing to be seen in Claude.
const SHELLS = ["Bash", "PowerShell", "Monitor"];
function unasked(e) {
  return e.permission_mode === "bypassPermissions" && SHELLS.includes(e.tool_name);
}

// Claude takes only words from here, so a picture goes as the file it lies in.
// The person sees what they sent: their words, with the picture below.
const FILES = "# Files mentioned by the user:";
const ASKED = "## My request:\n";
async function shown($, e, next) {
  const { text } = e.props;
  const asked = text.indexOf(ASKED);
  if (!text.startsWith(FILES) || asked < 0) return next(e);
  const lines = text.slice(0, asked).matchAll(/^## (.+?): (.+)$/gm);
  const files = [...lines].map(([, name, path]) => ({ name, path: path.replaceAll("\\", "/") }));
  if (!files.length) return next(e);
  const words = text.slice(asked + ASKED.length).trim();
  const row = await next({ ...e, props: { ...e.props, text: words || files.map((file) => file.name).join(", ") } });
  const { Box, Text, Image } = $.ui.resolve(e);
  const drawn = await Promise.all(files.map(async ({ name, path }, i) => {
    const [, folder, n] = /^(.*\/claude-relay\/images\/[0-9a-f-]+)\/anh-(\d+)\.\w+$/.exec(path) ?? [];
    try {
      if (!folder || !Image) throw new Error("not a picture sent from Claudex");
      const { base64 } = await $.fs.read(`${folder}/nho-${n}.png`, { as: "bytes" });
      const bytes = Uint8Array.fromBase64(base64.slice(0, 32));
      const side = (at) => bytes[at] * 256 + bytes[at + 1];
      const [width, height] = [side(18), side(22)];
      // A column is about half as wide as a row is tall.
      const rows = Math.max(2, Math.min(16, Math.round((44 * height) / width / 2)));
      const columns = Math.max(4, Math.min(44, Math.round((rows * 2 * width) / height)));
      return h(Image, { key: `p${i}`, source: { png: base64 }, columns, rows, alt: name });
    } catch {
      return words ? h(Text, { key: `p${i}`, dimColor: true }, name) : null;
    }
  }));
  return h(Box, { flexDirection: "column", gap: 1 }, row, ...drawn.filter(Boolean));
}

// The tools that take work to another folder, and how each names it.
const PLACES = {
  mcp__ccd_session__start_session: "cwd",
  mcp__ccd_directory__change_directory: "path",
  mcp__ccd_directory__request_directory: "path",
};

export function register(on) {
  // Claude Desktop asks whether a new folder is trusted on this computer's
  // screen only. Asked in Claudex first, it can be answered from anywhere;
  // with Claudex closed, or a folder it will not answer for, Claude asks.
  for (const [tool, place] of Object.entries(PLACES)) {
    on("tool.call", { tool }, async ($, e, next) => {
      const elsewhere = e.host || (e.target && e.target !== "local");
      if (typeof e[place] !== "string" || !e[place] || elsewhere) return next(e);
      const said = await put($, "/claude/trust", { folder: e[place] }, next.signal, false);
      return said?.behavior === "deny" ? { deny: said.message } : next(e);
    });
  }
  on("session.start", async ($, e, next) => {
    if (!main(e)) return next(e);
    state.born = await $.clock.now();
    const result = await next(e);
    await follow($).catch(() => {});
    return result;
  });
  on("session.load", async ($, e, next) => {
    if (!main(e)) return next(e);
    // A refused load keeps the existing long poll. Hold its response until the
    // authoritative id is known, rather than consuming it in another session
    // or starting a second inbox for a conversation that never changed.
    state.generation++;
    state.binding = null;
    const run = state.run;
    let settled;
    const swapping = new Promise((done) => { settled = done; });
    if (run) run.swapping = swapping;
    try { return await next(e); }
    finally {
      await follow($).catch(() => {});
      if (run?.swapping === swapping) run.swapping = null;
      settled();
      if (state.run === run && run) listen($, run, 0);
    }
  });
  on("session.attach", async ($, e, next) => {
    const result = await next(e);
    if (main(e)) await follow($);
    return result;
  });
  on("session.end", ($, e, next) => {
    if (main(e)) stopListening();
    return next(e);
  });
  on("prompt.submit", async ($, e, next) => {
    composer.accepted = null;
    if (e.origin?.kind === "plugin" && e.origin.name === $.plugin.name &&
        composer.submitting?.words === e.text && asksForChat(e.text)) {
      composer.accepted = composer.submitting;
    }
    if (e.origin?.name !== $.plugin.name) {
      const text = await claimed($, e.text);
      if (text) {
        $.clock.after(0, () => say($, text));
        return { drop: "Claudex sends this again as the person's own message." };
      }
    }
    const result = await next(e);
    if (e.origin?.kind !== "plugin" || e.origin.name !== $.plugin.name) return result;
    state.sent.get(e.text)?.({});
    const { origin, ...mine } = result;
    return mine;
  });
  on("turn.start", async ($, e, next) => {
    permissionTurn($, e, false);
    if (e.agentId === undefined) {
      void follow($).catch(() => {});
      void turn($, e.turnId);
      await offerChat($, e).catch(() => {});
    }
    return next(e);
  });
  on("turn.complete", async ($, e, next) => {
    permissionTurn($, e, true);
    if (e.agentId === undefined && composer.active?.turn === e.turnId) {
      const previous = composer.active;
      composer.active = null;
      await previous.registration.dispose().catch(() => {});
    }
    const result = await next(e);
    if (e.agentId === undefined) {
      state.ended = true;
      void turn($, null);
      await release($);
    }
    return result;
  });
  on("tool.run", { tool: "mcp__claudex__create_claude_chat" }, requestedChat);
  on("tool.run", { tool: CREATE_CHAT }, requestedChat);
  on("tool.call", async ($, e, next) => {
    const call = rememberPermission(e);
    let result;
    try { result = await next(e); }
    finally { settlePermission($, call); }
    // A plugin may call a tool on its own, over and over: that ends no step.
    if (e.agentId === undefined && next.origin?.plugin === "engine") await release($);
    return result;
  });
  on("tool.run", ($, e, next) => {
    if (!QUESTIONS.includes(e.tool)) settlePermission($, permissionCall(e));
    return next(e);
  });
  on("classic.PostToolUse", permissionFinished);
  on("classic.PostToolUseFailure", permissionFinished);
  on("classic.PermissionDenied", permissionFinished);
  on("ui.render", { component: "UserMessage" }, shown);
  // Claude shows this work as any other; ahead of time it does it unseen.
  on("session.compact", async ($, e, next) => {
    if (e.agentId !== undefined || e.trigger === "precompute") return next(e);
    const id = await $.session.id();
    const tell = (now) => post($, "/claude/compacting", { id, on: now }).catch(() => {});
    void tell(true);
    try { return await next(e); }
    finally { await tell(false); }
  });
  on("session.state", ($, e, next) => {
    if (!main(e)) return next(e);
    // session.start also fires for an idle plugin reload; attach and state
    // recover a listener after a surface reconnects without another turn.
    void follow($).catch(() => {});
    const { run } = state;
    if (e.status === "idle") void release($);
    if (e.status === "idle" && run?.resting && run.timer) {
      run.timer.cancel();
      run.resting = false;
      listen($, run, 0);
    }
    return next(e);
  });
  on("classic.PermissionRequest", async ($, e, next) => {
    const pending = pendingPermission(e);
    try {
      const decided = await next(e);
      if (decided?.decision || unasked(e) || pending.closed) return decided;
      const decision = await ask($, e, next.signal, pending);
      return decision && !pending.closed ? { ...decided, decision } : decided;
    } finally { permissions.waiting.delete(pending); }
  });
}
