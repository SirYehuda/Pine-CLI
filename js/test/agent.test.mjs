import http from "node:http";
import assert from "node:assert";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Agent } from "../src/agent.js";
import { makeToolRunner } from "../src/tools.js";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pine-test-"));
fs.writeFileSync(path.join(dir, "hello.txt"), "hello world\nsecond line\n");
fs.writeFileSync(path.join(dir, ".pinerules"), "Always use tabs.");

let calls = 0; const seen = [];
const server = http.createServer((req, res) => {
  let body = ""; req.on("data", d => body += d);
  req.on("end", () => {
    seen.push(JSON.parse(body)); calls++;
    res.setHeader("Content-Type", "application/json");
    if (calls === 1) res.end(JSON.stringify({ choices: [{ message: { role: "assistant", content: null, tool_calls: [
      { id: "c1", type: "function", function: { name: "read_file", arguments: JSON.stringify({ path: "hello.txt" }) } },
      { id: "c2", type: "function", function: { name: "write_file", arguments: JSON.stringify({ path: "out.txt", content: "new file" }) } }
    ] } }] }));
    else res.end(JSON.stringify({ choices: [{ message: { role: "assistant", content: "Done — created out.txt." } }] }));
  });
});
await new Promise(r => server.listen(0, "127.0.0.1", r));
const port = server.address().port;
const backupDir = fs.mkdtempSync(path.join(os.tmpdir(), "pine-bak-"));
const runner = makeToolRunner({ cwd: dir, ask: async () => true, autoApprove: true, backupDir });
const texts = [];
const agent = new Agent({ config: { baseUrl: `http://127.0.0.1:${port}/v1`, apiKey: "", model: "mock" }, runner, cwd: dir, mode: "code", onAssistant: t => texts.push(t) });
assert.match(agent.messages[0].content, /Always use tabs/);
const final = await agent.run("read hello and write out.txt");
server.close();
assert.match(final, /created out\.txt/);
assert.equal(texts.length, 1);
const toolMsgs = seen[1].messages.filter(m => m.role === "tool");
assert.equal(toolMsgs.length, 2);
assert.match(toolMsgs[0].content, /hello world/);
assert.equal(fs.readFileSync(path.join(dir, "out.txt"), "utf8"), "new file");
// edit then backup exists and read-only blocks writes
const runnerRO = makeToolRunner({ cwd: dir, ask: async () => true, autoApprove: true, backupDir, readOnly: true });
await assert.rejects(() => runnerRO.run("write_file", { path: "x.txt", content: "y" }), /disabled/);
fs.rmSync(dir, { recursive: true, force: true });
fs.rmSync(backupDir, { recursive: true, force: true });
console.log("pine test OK — modes, .pinerules, tools and read-only guard work");
