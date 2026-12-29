// MCP client test: connect to the mock server and call its tools.
import { McpServer, McpManager, toolName } from "../src/mcp.js";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const server = path.join(here, "mock-mcp.mjs");

const m = new McpManager();
const summary = await m.connectAll({ mock: { command: process.execPath, args: [server] } });
const s = summary[0];
if (s.status !== "ready") throw new Error(`server not ready: ${s.status} ${s.error}`);
if (s.tools !== 2) throw new Error(`expected 2 tools, got ${s.tools}`);

const defs = m.definitions();
if (defs.length !== 2) throw new Error(`expected 2 definitions, got ${defs.length}`);
const addDef = defs.find((d) => d.function.name === toolName("mock", "add"));
if (!addDef) throw new Error("add tool missing");
if (addDef.function.parameters.required[0] !== "a") throw new Error("schema not passed through");

const sum = await m.call(toolName("mock", "add"), { a: 2, b: 3 });
if (sum !== "2 + 3 = 5") throw new Error(`unexpected add result: ${sum}`);

const echo = await m.call(toolName("mock", "echo"), { text: "hi" });
if (echo !== "echo: hi") throw new Error(`unexpected echo result: ${echo}`);

const err = await m.servers.get("mock").callTool("nope", {});
if (!/unknown tool/.test(err)) throw new Error(`expected error text, got: ${err}`);

const missing = await m.call("mcp__nope__x", {});
if (missing !== undefined) throw new Error("unknown tool should resolve to undefined");

m.closeAll();
console.log("mcp test OK — stdio handshake, tools/list, tools/call and error paths work");
process.exit(0);
