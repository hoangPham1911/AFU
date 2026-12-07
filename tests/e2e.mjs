import assert from "node:assert/strict";
import { createHash } from "node:crypto";

const origin = process.env.AI_TEST_ORIGIN ?? "http://127.0.0.1:3000";
const operator = "demo-operator";
const admin = "demo-admin";
const reviewer = "demo-reviewer";
const other = "demo-other";

async function request(path, { token = operator, method = "GET", body, expected = 200 } = {}) {
  const headers = token ? { Authorization: `Bearer ${token}` } : {};
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(`${origin}${path}`, { headers, method, body: body && JSON.stringify(body) });
  const text = await response.text();
  assert.equal(response.status, expected, `${method} ${path}: ${text}`);
  return response.headers.get("content-type")?.includes("application/json") ? JSON.parse(text) : text;
}

assert.match(await request("/", { token: "" }), /Operations Desk/);
await request("/health/ready", { token: "", expected: 204 });
await request("/v1/session", { token: "", expected: 401 });
assert.equal((await request("/v1/session")).workspace, "demo");
await request("/v1/documents/scan", { method: "POST", expected: 403 });
await request("/v1/reviews", { expected: 403 });
assert.ok((await request("/v1/documents/scan", { token: admin, method: "POST" })).scanned >= 2);
const docs = await request("/v1/documents");
assert.ok(docs.some((doc) => doc.path.includes("may-b")));
assert.ok(!(await request("/v1/documents", { token: other })).some((doc) => doc.path.includes("may-b")));

const chat = await request("/v1/conversations", { method: "POST", expected: 201 });
const messages = `/v1/conversations/${chat.id}/messages`;
await request(messages, { token: other, expected: 404 });
const first = await request(messages, {
  method: "POST", body: { content: "ELT-0005 là gì, có hướng dẫn không?" },
});
assert.equal(first.status, "needs_clarification");
const next = await request(messages, { method: "POST", body: { content: "Máy B" } });
assert.equal(next.status, "answered");
assert.equal(next.input_tokens, 0);
assert.equal(next.output_tokens, 0);
assert.equal(next.evidence.length, 2);
const document = next.evidence.find((source) => source.kind === "document");
assert.match(document.title, /may-b/);
assert.match(await request(`/v1/sources/${document.version}`), /Máy B/);
await request(`/v1/sources/${document.version}`, { token: other, expected: 404 });

await request(`/v1/answers/${next.id}/feedback`, { method: "POST", expected: 202 });
const ticket = (await request("/v1/reviews", { token: reviewer })).find((row) => row.turn_id === next.id);
assert.ok(ticket);
await request(`/v1/reviews/${ticket.id}/decision`, {
  token: reviewer, method: "POST", expected: 204,
  body: { action: "approve", answer: "Đã đối chiếu hướng dẫn mẫu dành cho máy B." },
});
const history = await request(messages);
assert.equal(history.length, 2);
assert.match(history[1].answer, /Đã đối chiếu/);
assert.deepEqual([history[1].input_tokens, history[1].output_tokens], [0, 0]);

const report = await request(messages, { method: "POST", body: { content: "Thống kê mã lỗi cho máy B" } });
assert.match(report.answer, /1 bản ghi.*máy B/);
const approved = await request(messages, { method: "POST", body: { content: "ELT-0005 trên máy B là gì?" } });
await request(`/v1/answers/${approved.id}/feedback`, { method: "POST", expected: 202 });
const sample = (await request("/v1/reviews", { token: reviewer })).find((row) => row.turn_id === approved.id);
await request(`/v1/reviews/${sample.id}/decision`, {
  token: reviewer, method: "POST", expected: 204,
  body: { action: "approve", answer: "Bản mẫu cho mô-đun B.", training_allowed: true },
});
await request("/v1/datasets", { method: "POST", expected: 403 });
const dataset = await request("/v1/datasets", { token: admin, method: "POST", expected: 201 });
assert.ok(dataset.samples >= 1);
for (const [name, hash] of Object.entries(dataset.files)) {
  const file = await request(`/v1/datasets/${dataset.id}/${name}`, { token: admin });
  assert.equal(createHash("sha256").update(file).digest("hex"), hash.sha256);
}
if (process.env.AI_TEST_SEMANTIC === "1") {
  const indexed = await request("/v1/documents/semantic", { token: admin, method: "POST" });
  assert.ok(indexed.profile.startsWith("operations_"));
  const same = await request("/v1/documents/semantic", { token: admin, method: "POST" });
  assert.equal(same.indexed, 0);
  const result = await request(messages, {
    method: "POST", body: { content: "Quy trình zzzunmatched" },
  });
  assert.equal(result.status, "answered");
  assert.ok(result.evidence.some((source) => source.kind === "document"));
  console.log("OK: Qdrant real service, indexed and read with deterministic test embeddings");
}
if (process.env.AI_TEST_MEDIA === "1") {
  const headers = { Authorization: `Bearer ${admin}` };
  const inspect = await fetch(`${origin}/v1/transcribe?format=wav`, { method: "POST", headers, body: "test audio" });
  assert.equal(inspect.status, 200);
  assert.match((await inspect.json()).text, /ELT-0005/);
  const png = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), Buffer.from("fixture")]);
  const upload = await fetch(`${origin}/v1/documents/upload?name=fixture.png`, { method: "POST", headers, body: png });
  assert.equal(upload.status, 201, await upload.clone().text());
  const stored = await upload.json();
  const poor = await fetch(`${origin}/v1/documents/upload?name=low.png`, {
    method: "POST", headers, body: Buffer.concat([png, Buffer.from("LOW")]),
  });
  assert.equal(poor.status, 400);
  await request("/v1/documents/scan", { token: admin, method: "POST" });
  const image = (await request("/v1/documents")).find((doc) => doc.path === stored.path);
  assert.ok(image?.active_version);
  await request(`/v1/sources/${image.active_version}`);
  await request(`/v1/documents/${image.id}/withdraw`, { token: admin, method: "POST", expected: 204 });
  await request(`/v1/sources/${image.active_version}`, { expected: 404 });
  console.log("OK: OCR and audio adapters, source withdrawal and low-confidence OCR");
}
if (process.env.AI_TEST_FCC === "1") {
  const cloudOne = await request(messages, { method: "POST", body: { content: "Remember the blue sample." } });
  assert.deepEqual([cloudOne.input_tokens, cloudOne.output_tokens], [12, 5]);
  const cloudTwo = await request(messages, { method: "POST", body: { content: "What sample did I mention?" } });
  assert.equal(cloudTwo.answer, "The blue sample.");
  assert.deepEqual([cloudTwo.input_tokens, cloudTwo.output_tokens], [32, 9]);
  await request(messages, { method: "POST", body: { content: "Trigger quota error." }, expected: 429 });
  const afterFailure = await request(messages);
  assert.equal(afterFailure.at(-1).id, cloudTwo.id);
  assert.deepEqual([afterFailure.at(-1).input_tokens, afterFailure.at(-1).output_tokens], [32, 9]);
  if (process.env.AI_TEST_FCC_FALLBACK === "1") {
    const fallback = await request(messages, { method: "POST", body: { content: "Test fallback." } });
    assert.equal(fallback.model, "fixture/backup");
    const strong = await request(messages, { method: "POST", body: { content: "Compare three public examples." } });
    assert.equal(strong.model, "fixture/strong");
  }
  console.log("OK: FCC fixture context, 429, token counts and persistence");
}
console.log("OK: login, scope, index, clarification, citations, feedback and review");
