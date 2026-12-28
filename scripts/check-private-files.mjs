#!/usr/bin/env node

import { execFileSync } from "node:child_process";

const ALLOWED_PACK_FILES = new Set([
  "packs/demo-fictional.md",
  "packs/demo-fictional.nwpkg.json",
]);

const BLOCKED_PREFIXES = [
  ".codex/",
  ".handoff/",
  ".idea/",
  "data/",
  "plans/",
  "release/",
];

const BLOCKED_ROOT_FILES = new Set([
  "DESIGN-ALGO.md",
  "DESIGN-LEVELS.md",
  "DESIGN-PACK-V2.md",
  "DESIGN.md",
  "REQUIREMENTS.md",
  "WORKSPACE_CONTEXT.md",
  "plan.md",
]);

const mode = process.argv[2];
if (mode !== "--staged" && mode !== "--tree") {
  console.error("用法：node scripts/check-private-files.mjs --staged|--tree");
  process.exit(2);
}

function git(args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
}

function validatePath(rawPath) {
  const path = rawPath.replaceAll("\\", "/");
  if (ALLOWED_PACK_FILES.has(path)) {
    return [];
  }

  const errors = [];
  if (path.startsWith("packs/")) {
    errors.push("packs/ 仅允许内置虚构示例 demo-fictional");
  }
  if (BLOCKED_PREFIXES.some((prefix) => path.startsWith(prefix))) {
    errors.push("命中禁止提交的本地/过程目录");
  }
  if (BLOCKED_ROOT_FILES.has(path)) {
    errors.push("命中禁止提交的本地过程文档");
  }
  if (/\.(?:nwpkg|napkg)\.json$/i.test(path)) {
    errors.push("禁止提交协议包 JSON");
  }
  return errors;
}

const raw = mode === "--staged"
  ? git(["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"])
  : git(["ls-files", "-z"]);
const files = raw.split("\0").filter(Boolean);
const violations = files.flatMap((path) =>
  validatePath(path).map((reason) => `${path}: ${reason}`),
);

if (violations.length > 0) {
  console.error("检测到禁止提交的文件：");
  for (const violation of violations) {
    console.error(`- ${violation}`);
  }
  console.error("真实协议包请保存在 data/packs/ 等本地忽略目录，不得写入 Git。");
  process.exit(1);
}

console.log(`隐私文件检查通过（${files.length} 个文件）。`);
