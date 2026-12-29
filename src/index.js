#!/usr/bin/env node
import { main } from "./cli.js";
main().catch((e) => { console.error(`\x1b[31merror:\x1b[0m ${e.stack || e.message || e}`); process.exit(1); });
