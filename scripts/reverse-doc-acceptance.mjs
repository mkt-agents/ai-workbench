import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";

const phases = ["baseline", "cross-repo", "covered", "maintenance", "backfill"];
const engines = ["deepseek-harness", "tianji"];
const repositories = ["orders-api", "fulfillment-worker"];
const marker = "reverse-doc-acceptance-v1\n";
const signature = { GIT_AUTHOR_NAME: "Reverse Doc QA", GIT_AUTHOR_EMAIL: "qa@example.invalid",
  GIT_COMMITTER_NAME: "Reverse Doc QA", GIT_COMMITTER_EMAIL: "qa@example.invalid" };

function git(repo, args, date) {
  return execFileSync("git", ["-c", "commit.gpgsign=false", "-C", repo, ...args], {
    env: { ...process.env, ...signature, ...(date ? { GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date } : {}) },
    encoding: "utf8", stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function order(minimum, variable = "order") {
  return "export function confirmOrder(" + variable + ") {\n" +
    "  if (" + variable + '.status !== "draft" || ' + variable + ".items.length < " + minimum + ") return null;\n" +
    "  return { orderId: " + variable + '.id, event: "order.confirmed" };\n}\n';
}

function worker(priority) {
  return 'export function scheduleFulfillment(event) {\n' +
    '  if (event.event !== "order.confirmed") return null;\n' +
    '  return { orderId: event.orderId, priority: "' + priority + '" };\n}\n';
}

function fixtureCommit(repo, file, body, phase, day) {
  writeFileSync(join(repo, file), body, "utf8");
  git(repo, ["add", "--", file]);
  git(repo, ["commit", "-m", phase], "2021-06-" + day + "T12:00:00+00:00");
  git(repo, ["tag", "qa-" + phase]);
}

function initialize(root, engine) {
  for (const name of [...repositories, "docs"]) {
    const repo = join(root, engine, name);
    mkdirSync(repo, { recursive: true });
    git(repo, ["init", "-b", "main"]);
    if (name === "orders-api") {
      fixtureCommit(repo, "orders.js", order(1), "baseline", 10);
      fixtureCommit(repo, "orders.js", order(2), "cross-repo", 11);
      fixtureCommit(repo, "receipt.js", 'export const receiptKey = orderId => "receipt-" + orderId;\n', "covered", 12);
      fixtureCommit(repo, "orders.js", order(2, "draft"), "maintenance", 13);
      fixtureCommit(repo, "orders.js", order(3, "draft"), "backfill", 14);
    } else if (name === "fulfillment-worker") {
      fixtureCommit(repo, "worker.js", worker("normal"), "baseline", 10);
      fixtureCommit(repo, "worker.js", worker("expedited"), "cross-repo", 11);
    } else {
      mkdirSync(join(repo, "handbook"));
      fixtureCommit(repo, "handbook/README.md", "# Order processing\n", "baseline", 10);
      continue;
    }
    git(repo, ["switch", "--detach", "qa-baseline"]);
    git(repo, ["branch", "-f", "main", "qa-baseline"]);
    git(repo, ["switch", "main"]);
  }
}

function advance(root, engine, phase) {
  if (!engines.includes(engine) || !phases.slice(1).includes(phase)) throw new Error("Unknown engine or phase");
  if (readFileSync(join(root, "reverse-doc-fixture.json"), "utf8") !== marker) {
    throw new Error("Only a generated fixture workspace can be advanced");
  }
  const stage = phases.indexOf(phase);
  const commands = repositories.map(name => {
    const repo = join(root, engine, name);
    const target = name === "fulfillment-worker" && stage > 1 ? "cross-repo" : phase;
    const previous = name === "fulfillment-worker" && stage > 1 ? "cross-repo" : phases[stage - 1];
    if (realpathSync(repo) !== repo || realpathSync(git(repo, ["rev-parse", "--show-toplevel"])) !== repo ||
        git(repo, ["branch", "--show-current"]) !== "main" || git(repo, ["status", "--porcelain"]) ||
        git(repo, ["rev-parse", "HEAD"]) !== git(repo, ["rev-parse", "qa-" + previous])) {
      throw new Error(repo + " is not at the clean preceding fixture checkpoint");
    }
    return [repo, ["merge", "--ff-only", "qa-" + target]];
  });
  for (const [repo, args] of commands) git(repo, args);
}

const [command = "create", root, engine, phase] = process.argv.slice(2);
if (command === "create") {
  const fixture = mkdtempSync(join(tmpdir(), "reverse-doc-acceptance-"));
  for (const name of engines) initialize(fixture, name);
  writeFileSync(join(fixture, "reverse-doc-fixture.json"), marker);
  console.log(fixture);
} else if (command === "advance" && root && engine && phase && basename(resolve(root)).startsWith("reverse-doc-acceptance-")) {
  advance(realpathSync(root), engine, phase);
} else {
  throw new Error("Usage: node scripts/reverse-doc-acceptance.mjs create | advance <fixture-root> <deepseek-harness|tianji> <phase>");
}
