const byId = (id) => document.getElementById(id);
const views = {
  chat: ["Tra cứu", "Tra cứu vận hành"],
  documents: ["Tài liệu", "Kho tài liệu"],
  reviews: ["Phiếu duyệt", "Hàng chờ chuyên gia"],
};
const statuses = {
  answered: "Đã trả lời",
  partial: "Có kết quả một phần",
  needs_clarification: "Cần bổ sung",
  pending_review: "Chờ chuyên gia",
  approved: "Đã duyệt",
  dismissed: "Đã đóng",
  pending: "Chờ duyệt",
};
let token = "";
let actor = null;
let conversation = null;
let activeView = "chat";
let busy = false;
let sequence = 0;
let session = 0;
let knownDocuments = [];

function element(tag, text, className) {
  const item = document.createElement(tag);
  if (text !== undefined) item.textContent = text;
  if (className) item.className = className;
  return item;
}

function action(text, handler, className = "secondary") {
  const button = element("button", text, className);
  button.type = "button";
  button.addEventListener("click", async () => {
    const current = session;
    button.disabled = true;
    try {
      await handler();
    } catch (error) {
      if (current === session) notice(error.message, true);
    } finally {
      button.disabled = false;
    }
  });
  return button;
}

async function api(path, options = {}) {
  const headers = { Authorization: `Bearer ${token}` };
  if (options.body !== undefined) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {
    method: options.method ?? "GET",
    headers,
    body: options.file ?? (options.body === undefined ? undefined : JSON.stringify(options.body)),
    cache: "no-store",
  });
  if (!response.ok) {
    const detail = await response.text();
    throw new Error(detail || `Lỗi HTTP ${response.status}`);
  }
  if (options.blob) return response.blob();
  if (response.headers.get("content-type")?.includes("application/json")) return response.json();
  return undefined;
}

function notice(text, isError = false) {
  const box = byId("notice");
  box.textContent = text;
  box.hidden = !text;
  box.classList.toggle("error", isError);
}

function logout() {
  session++;
  sequence++;
  token = "";
  actor = null;
  conversation = null;
  busy = false;
  byId("send").disabled = false;
  byId("question").value = "";
  byId("filter-docs").value = "";
  knownDocuments = [];
  for (const id of ["messages", "history", "document-list", "review-list", "scan-result", "dataset-files"]) {
    byId(id).replaceChildren();
  }
  byId("scan-result").hidden = true;
  byId("dataset-files").hidden = true;
  byId("shell").hidden = true;
  byId("login").hidden = false;
  byId("token").focus();
}

byId("login-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const input = byId("token");
  const button = event.submitter;
  button.disabled = true;
  byId("login-error").textContent = "";
  token = input.value.trim();
  try {
    actor = await api("/v1/session");
    session++;
    input.value = "";
    byId("actor-name").textContent = actor.id;
    byId("actor-scope").textContent = actor.workspace;
    byId("avatar").textContent = actor.id.charAt(0).toUpperCase();
    byId("review-nav").hidden = actor.role === "operator";
    byId("scan").hidden = actor.role !== "admin";
    byId("upload").hidden = actor.role !== "admin";
    byId("upload-folder").hidden = actor.role !== "admin";
    byId("upload").disabled = false;
    byId("upload-folder").disabled = false;
    byId("scan").disabled = false;
    byId("export-data").hidden = actor.role !== "admin";
    byId("login").hidden = true;
    byId("shell").hidden = false;
    conversation = null;
    renderChat([]);
    await openView("chat");
    await Promise.all([loadConversations(), loadOverview()]);
  } catch (error) {
    if (!actor) {
      token = "";
      byId("login-error").textContent = error.message;
    } else {
      notice(error.message, true);
    }
  } finally {
    button.disabled = false;
  }
});
byId("logout").addEventListener("click", logout);

async function openView(name) {
  if (!(name in views) || (name === "reviews" && actor?.role === "operator")) return;
  activeView = name;
  notice("");
  byId("breadcrumb").textContent = views[name][0];
  byId("view-title").textContent = views[name][1];
  for (const key of Object.keys(views)) byId(`view-${key}`).hidden = key !== name;
  for (const button of document.querySelectorAll("[data-view]")) {
    const selected = button.dataset.view === name;
    button.classList.toggle("active", selected);
    if (selected) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  if (name === "documents") await loadDocuments();
  if (name === "reviews") await loadReviews();
}

for (const button of document.querySelectorAll("[data-view], [data-open]")) {
  button.addEventListener("click", () => openView(button.dataset.view ?? button.dataset.open)
    .catch((error) => notice(error.message, true)));
}

async function loadOverview() {
  const current = session;
  const stats = await api("/v1/overview");
  if (current !== session) return;
  byId("document-count").textContent = stats.documents;
  byId("catalog-count").textContent = stats.catalog_entries;
  byId("pending-count").textContent = stats.pending_reviews;
  byId("semantic").hidden = !stats.semantic || actor.role !== "admin";
  byId("ops-status").hidden = actor.role !== "admin";
  byId("audio").hidden = !stats.transcription;
}

async function loadConversations() {
  const current = session;
  const entries = await api("/v1/conversations");
  if (current !== session) return;
  const buttons = entries.map(({ id, title }) => {
    const button = action(title, () => openConversation(id), id === conversation ? "current" : "");
    if (id === conversation) button.setAttribute("aria-current", "true");
    return button;
  });
  byId("history").replaceChildren(...buttons);
}

function messagePath(id) {
  return `/v1/conversations/${encodeURIComponent(id)}/messages`;
}

async function openConversation(id) {
  const current = ++sequence;
  conversation = id;
  await openView("chat");
  renderChat([]);
  const turns = await api(messagePath(id));
  if (current !== sequence || activeView !== "chat") return;
  renderChat(turns);
  await loadConversations();
}

byId("new-chat").addEventListener("click", () => {
  sequence++;
  conversation = null;
  renderChat([]);
  openView("chat").then(loadConversations).catch((error) => notice(error.message, true));
  byId("question").focus();
});

function renderChat(turns) {
  byId("welcome").hidden = turns.length !== 0;
  byId("messages").replaceChildren();
  for (const turn of turns) renderTurn(turn);
}

function renderTurn(turn) {
  byId("messages").append(element("div", turn.question, "message-question"));
  const answer = element("article", undefined, "message-answer");
  const meta = element("div", undefined, "message-meta");
  meta.append(element("strong", "Trợ lý"), element("span", statuses[turn.status] ?? "Đã trả lời"));
  if (turn.route) {
    const tier = turn.route === "strong" ? "AI mạnh" : "AI nhẹ";
    const route = element("span", `${tier}${turn.model ? " · " + turn.model : ""}`, "usage");
    if (turn.route_reason) route.title = turn.route_reason;
    meta.append(route);
  } else if (turn.model) meta.append(element("span", turn.model));
  const format = (count) => Number.isSafeInteger(count) ? count.toLocaleString("vi-VN") : "—";
  meta.append(
    element("span", `Input ${format(turn.input_tokens)} tokens`, "usage"),
    element("span", `Output ${format(turn.output_tokens)} tokens`, "usage"),
  );
  answer.append(meta, element("p", turn.answer), sources(turn.evidence));
  answer.append(action("Báo cần xem lại", async () => {
    await api(`/v1/answers/${encodeURIComponent(turn.id)}/feedback`, { method: "POST" });
    notice("Đã ghi nhận phản hồi.");
    await loadOverview();
  }, "text-button"));
  byId("messages").append(answer);
}

function sources(items) {
  const list = element("ul", undefined, "sources");
  for (const source of items ?? []) {
    const item = element("li");
    const title = source.page ? `${source.title} · Trang ${source.page}` : source.title;
    if (source.version) {
      item.append(action(title, () => download(source.version, source.title), "text-button"));
    } else {
      item.append(element("strong", title));
    }
    if (source.excerpt) item.append(element("span", source.excerpt));
    list.append(item);
  }
  return list;
}

async function download(version, path) {
  await downloadFile(`/v1/sources/${encodeURIComponent(version)}`, path);
}

async function downloadFile(urlPath, path) {
  const current = session;
  const blob = await api(urlPath, { blob: true });
  if (current !== session) return;
  const url = URL.createObjectURL(blob);
  const link = element("a");
  link.href = url;
  link.download = path.split(/[\\/]/).pop() || "tai-lieu";
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 5_000);
}

async function sendQuestion(question) {
  if (busy || !question.trim()) return;
  const current = session;
  const view = sequence;
  busy = true;
  byId("send").disabled = true;
  notice("Đang tìm thông tin…");
  try {
    let id = conversation;
    if (!id) {
      const entry = await api("/v1/conversations", { method: "POST" });
      if (current !== session || view !== sequence) return;
      id = entry.id;
      conversation = id;
    }
    const turn = await api(messagePath(id), { method: "POST", body: { content: question } });
    if (current !== session || view !== sequence) return;
    byId("welcome").hidden = true;
    renderTurn(turn);
    byId("question").value = "";
    notice("");
    await Promise.all([loadConversations(), loadOverview()]);
  } catch (error) {
    if (current === session && view === sequence) notice(error.message, true);
  } finally {
    if (current === session) {
      busy = false;
      byId("send").disabled = false;
    }
  }
}

byId("chat-form").addEventListener("submit", (event) => {
  event.preventDefault();
  sendQuestion(byId("question").value);
});
byId("question").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    byId("chat-form").requestSubmit();
  }
});
for (const button of document.querySelectorAll("[data-question]")) {
  button.addEventListener("click", () => {
    byId("question").value = button.dataset.question;
    byId("question").focus();
  });
}

byId("audio").addEventListener("click", () => byId("audio-file").click());
byId("audio-file").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  event.target.value = "";
  if (!file) return;
  const current = session;
  const pending = sequence;
  byId("audio").disabled = true;
  try {
    const query = new URLSearchParams({ format: file.name.split(".").pop().toLowerCase() });
    const transcript = await api(`/v1/transcribe?${query}`, { method: "POST", file });
    if (session !== current || pending !== sequence) return;
    byId("question").value = transcript.text;
    byId("question").focus();
    notice("Bạn có thể sửa bản chép trước khi gửi.");
  } catch (error) {
    if (session === current) notice(error.message, true);
  } finally {
    byId("audio").disabled = false;
  }
});

async function loadDocuments() {
  const current = session;
  const entries = await api("/v1/documents");
  if (current !== session) return;
  knownDocuments = entries;
  renderDocuments();
}

function renderDocuments() {
  const query = byId("filter-docs").value.trim().toLocaleLowerCase("vi-VN");
  const entries = knownDocuments.filter((entry) => entry.path.toLocaleLowerCase("vi-VN").includes(query));
  const items = entries.map((doc) => {
    const row = element("li", undefined, "record");
    const title = element("div", undefined, "record-main");
    title.append(element("strong", doc.path), element("p",
      doc.withdrawn ? "Đã thu hồi" : !doc.active_version ? "Chưa có phiên bản đang dùng"
        : doc.index_mode === "filename" ? "Chỉ lập chỉ mục tên tệp" : "Đã lập chỉ mục nội dung"));
    const actions = element("div", undefined, "record-actions");
    if (doc.active_version && !doc.withdrawn) {
      actions.append(action("Tải bản gốc", () => download(doc.active_version, doc.path)));
      if (actor.role === "admin") {
        actions.append(action("Thu hồi", async () => {
          if (!window.confirm(`Thu hồi tài liệu “${doc.path}”?`)) return;
          await api(`/v1/documents/${encodeURIComponent(doc.id)}/withdraw`, {method: "POST"});
          await Promise.all([loadDocuments(), loadOverview()]);
        }, "text-button"));
      }
    }
    row.append(title, actions);
    return row;
  });
  byId("document-list").replaceChildren(...(items.length ? items : [
    element("li", query ? "Không tìm thấy tệp phù hợp." : "Chưa có tài liệu. Quản trị viên có thể quét thư mục nguồn.", "record"),
  ]));
}

byId("filter-docs").addEventListener("input", renderDocuments);

byId("scan").addEventListener("click", () => runScan());

// `uploaded` is the upload summary shown again once indexing finishes.
async function runScan(uploaded = "", uploadFailed = false) {
  const current = session;
  const button = byId("scan");
  button.disabled = true;
  notice(uploaded ? `${uploaded}\nĐang lập chỉ mục tệp mới…` : "Đang quét thư mục…");
  try {
    const result = await api("/v1/documents/scan", { method: "POST" });
    if (current !== session) return;
    notice(uploaded, uploadFailed);
    const box = byId("scan-result");
    box.hidden = false;
    box.textContent = [
      `Đã quét ${result.scanned} tệp · Cập nhật ${result.changed} · Ngừng phục vụ ${result.missing}`,
      ...result.issues,
    ].join("\n");
    await Promise.all([loadDocuments(), loadOverview()]);
  } catch (error) {
    if (current === session) notice(error.message, true);
  } finally {
    button.disabled = false;
  }
}

byId("ops-status").addEventListener("click", async () => {
  const current = session;
  const box = byId("status-result");
  try {
    const s = await api("/v1/status");
    if (current !== session) return;
    const lines = [
      `Tài liệu: ${s.documents.active} đang phục vụ · ${s.documents.content_indexed} đọc nội dung · ${s.documents.filename_only} chỉ tên tệp · ${s.documents.withdrawn} thu hồi · ${s.documents.missing} mất tệp`,
      `Phiếu duyệt chờ: ${s.reviews.pending}${s.reviews.oldest_minutes != null ? ` (cũ nhất ${s.reviews.oldest_minutes} phút)` : ""}`,
    ];
    if (s.scans.length) {
      const last = s.scans[0];
      lines.push(`Lần quét gần nhất ${last.at}: ${last.scanned} tệp · cập nhật ${last.changed} · lỗi ${last.issues}`);
    }
    if (s.vectors) lines.push(`Vector ${s.vectors.profile}: còn ${s.vectors.chunks_waiting} đoạn chưa đồng bộ`);
    if (s.models) {
      lines.push(`Model nhẹ: ${s.models.light.join(", ") || "—"} · Model mạnh: ${s.models.strong.join(", ") || "—"}`);
      const budget = s.models.strong_daily_tokens ? ` / ${s.models.strong_daily_tokens}` : "";
      lines.push(`Token model mạnh hôm nay: ${s.models.strong_tokens_today}${budget} · Chuyển dự phòng: ${s.fallbacks_today}`);
    } else lines.push("AI cloud: chưa bật");
    for (const u of s.usage_today) {
      lines.push(`  ${u.route ?? "—"} · ${u.model ?? "—"}: ${u.answers} câu · ${u.input_tokens}/${u.output_tokens} token`);
    }
    box.textContent = lines.join("\n");
    box.hidden = false;
  } catch (error) {
    if (current === session) notice(error.message, true);
  }
});

byId("upload").addEventListener("click", () => byId("upload-file").click());
byId("upload-folder").addEventListener("click", () => byId("upload-directory").click());
byId("semantic").addEventListener("click", async () => {
  const button = byId("semantic");
  const current = session;
  button.disabled = true;
  try {
    const result = await api("/v1/documents/semantic", { method: "POST" });
    if (current === session) notice(result.indexed ? `Đã cập nhật ${result.indexed} đoạn văn bản.` : "Chỉ mục vector đã đồng bộ.");
  } catch (error) {
    if (current === session) notice(error.message, true);
  } finally {
    button.disabled = false;
  }
});
async function uploadSelection(input, folder) {
  const files = Array.from(input.files);
  input.value = "";
  if (!files.length || byId("upload").disabled) return;
  if (byId("scan").disabled) {
    notice("Đợi lượt quét hiện tại hoàn tất rồi chọn lại tệp.", true);
    return;
  }
  const batch = folder ? crypto.randomUUID() : null;
  const current = session;
  const controls = [byId("upload"), byId("upload-folder"), byId("scan")];
  controls.forEach((control) => { control.disabled = true; });
  let received = 0;
  let lastPath = "";
  const failures = [];
  try {
    for (const [index, file] of files.entries()) {
      if (current !== session) return;
      notice(`Đang tải tệp ${index + 1}/${files.length}…`);
      try {
        const query = new URLSearchParams({ name: file.name });
        if (folder) {
          query.set("relative_path", file.webkitRelativePath);
          query.set("batch", batch);
        }
        const result = await api(`/v1/documents/upload?${query}`, { method: "POST", file });
        received++;
        lastPath = result.path;
      } catch (error) {
        failures.push(`${file.webkitRelativePath || file.name} · ${error.message}`);
      }
    }
    if (current !== session) return;
    const summary = files.length === 1 && received
      ? `Đã nhận “${lastPath}”.`
      : `Đã nhận ${received}/${files.length} tệp.`;
    const details = failures.slice(0, 6);
    if (failures.length > details.length) details.push(`Còn ${failures.length - details.length} tệp lỗi.`);
    const message = [summary, ...details].join("\n");
    // Uploaded files are searchable only after indexing, so index right away.
    if (received) await runScan(message, failures.length > 0);
    else notice(message, true);
  } finally {
    if (current === session) controls.forEach((control) => { control.disabled = false; });
  }
}

byId("upload-file").addEventListener("change", (event) => uploadSelection(event.target, false));
byId("upload-directory").addEventListener("change", (event) => uploadSelection(event.target, true));

async function loadReviews() {
  const current = session;
  const reviews = await api("/v1/reviews");
  if (current !== session) return;
  const items = reviews.map((review) => {
    const row = element("li", undefined, "record review");
    row.append(element("span", statuses[review.status], "pill"), element("strong", review.question),
      element("p", review.reason), sources(review.evidence));
    if (review.status === "pending") {
      const input = element("textarea", undefined, "review-editor");
      input.value = review.answer;
      input.setAttribute("aria-label", "Đáp án đã xác minh");
      const allowed = element("input");
      allowed.type = "checkbox";
      const consent = element("label", undefined, "permission");
      consent.append(allowed, document.createTextNode(" Tôi đã xác minh quyền sử dụng và dữ liệu cá nhân đã được loại bỏ."));
      const actions = element("div", undefined, "record-actions");
      const submit = async (decision) => {
        await api(`/v1/reviews/${encodeURIComponent(review.id)}/decision`, {
          method: "POST", body: { action: decision, answer: input.value, training_allowed: allowed.checked },
        });
        await Promise.all([loadReviews(), loadOverview()]);
      };
      actions.append(action("Duyệt đáp án", () => submit("approve"), "primary"),
        action("Đóng phiếu", () => submit("dismiss")));
      row.append(input, consent, actions);
    } else {
      row.append(element("p", review.answer));
    }
    return row;
  });
  byId("review-list").replaceChildren(...(items.length ? items : [
    element("li", "Chưa có phiếu duyệt.", "record"),
  ]));
}

byId("refresh-reviews").addEventListener("click", () => loadReviews().catch((error) => notice(error.message, true)));

byId("export-data").addEventListener("click", async () => {
  const button = byId("export-data");
  const current = session;
  button.disabled = true;
  try {
    const data = await api("/v1/datasets", { method: "POST" });
    if (current !== session) return;
    const files = byId("dataset-files");
    files.hidden = false;
    const buttons = ["manifest.json", ...Object.keys(data.files)].map((name) => action(name, () =>
      downloadFile(`/v1/datasets/${encodeURIComponent(data.id)}/${encodeURIComponent(name)}`, name)));
    files.replaceChildren(element("span", `${data.samples} mẫu`, "pill"), ...buttons);
  } catch (error) {
    if (current === session) notice(error.message, true);
  } finally {
    button.disabled = false;
  }
});
