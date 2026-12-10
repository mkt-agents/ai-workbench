// Browser regression: start npm run dev, open it with playwright-cli, then run
// playwright-cli run-code --filename <absolute path to this file>.
// All database and Git responses stay inside the isolated browser session.
async (page) => {
  const origin = new URL(page.url()).origin;
  await page.addInitScript(() => {
    const root = "D:/qa/ai-workbench";
    const other = "D:/qa/standalone-tools";
    const projects = [root, other].map((path, index) => ({
      id: index + 1, path, name: path.split("/").pop(), last_opened_at: "",
    }));
    let callback = 0;
    window.__qaRefresh = { calls: [], revision: "before", clean: false, fail: false, delay: 0 };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      transformCallback: () => ++callback,
      unregisterCallback: () => {},
      convertFileSrc: path => path,
      invoke: async (cmd, args = {}) => {
        const qa = window.__qaRefresh;
        qa.calls.push({ cmd, args });
        if (cmd === "plugin:app|version") return "999.0.0";
        if (cmd === "plugin:event|listen") return ++callback;
        if (cmd === "settings_load") return {};
        if (cmd === "db_load") {
          const tables = {
            recent_projects: projects,
            git_workspaces: [{ id: 1, path: root, name: "ai-workbench", created_at: "" }],
            git_accounts: [{ id: "qa", name: "Dev", email: "dev@example.test", created_at: "", updated_at: "" }],
          };
          return (tables[args.table] || []).map(columns => ({ columns }));
        }
        if (cmd === "git_summarize_repos") {
          if (qa.delay) await new Promise(resolve => setTimeout(resolve, qa.delay));
          if (qa.fail) throw new Error("QA Git status unavailable");
          return (args.paths || []).map(path => ({
            path, name: path.split("/").pop(), branch: "main", dirtyCount: qa.clean ? 0 : 1,
            ahead: 0, behind: 0, hasUpstream: true, hasCommits: true, isGit: true,
            userName: "Dev", userEmail: "dev@example.test", originUrl: "",
            status: qa.clean ? [] : [{ path: "README.md", indexStatus: " ", workTreeStatus: "M", group: "unstaged" }],
            operation: null, conflictCount: 0,
          }));
        }
        if (cmd === "git_diff") return `diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-old\n+${qa.revision}\n`;
        if (cmd === "git_merge_state") return { operation: null, conflicted: [], message: "", oursLabel: "", theirsLabel: "" };
        return [];
      },
    };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    localStorage.setItem("workbench-settings", JSON.stringify({
      state: { settings: { theme: "dark", language: "zh-CN", currentGitRepo: root } }, version: 0,
    }));
    localStorage.setItem("workbench-git-subtab", "commit");
    localStorage.setItem("workbench-commit-filter", "ws-1");
  });
  await page.route("https://api.github.com/**", route => route.fulfill({ json: { tag_name: "v0.0.0", html_url: "https://example.test" } }));
  await page.route("https://data.jsdelivr.com/**", route => route.fulfill({ json: { tags: {}, versions: ["0.0.0"] } }));
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto(`${origin}/?qa=commit-refresh#git`);
  await page.locator(".cl-file-name").first().waitFor();
  await page.locator(".cl-file-name").first().click();
  await page.locator(".cl-split-diff").getByText("before", { exact: true }).first().waitFor();

  const checks = [];
  const failures = [];
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const check = async (name, action) => {
    try { await action(); checks.push(name); }
    catch (error) { failures.push(`${name}: ${error.message}`); }
  };
  const refresh = page.locator(".cl-toolbar").getByRole("button", { name: "刷新", exact: true });
  const waitForRefresh = () => page.waitForFunction(() => document.querySelector('.cl-toolbar button[title="刷新"]')?.disabled === false);
  await page.evaluate(() => Object.assign(window.__qaRefresh, { calls: [], revision: "after", delay: 350 }));
  await refresh.click();
  await check("manual refresh shows loading", async () => {
    assert(await refresh.isDisabled() && await refresh.locator(".spin").count() === 1, "No loading feedback");
  });
  await waitForRefresh();
  await check("manual refresh bypasses cache and updates the open diff", async () => {
    const reads = await page.evaluate(() => window.__qaRefresh.calls.filter(call => call.cmd === "git_summarize_repos").length);
    assert(reads > 0 && (await page.locator(".cl-split-diff").innerText()).includes("after"), "Cached status or diff remained");
  });
  await check("manual refresh confirms completion", async () => {
    assert((await page.getByRole("status").allTextContents()).some(text => text.includes("已刷新")), "No completion feedback");
  });
  await check("switching scopes clears the previous repository diff", async () => {
    await page.getByRole("button", { name: "选择工作区", exact: true }).click();
    await page.getByRole("option", { name: "standalone-tools", exact: true }).click();
    assert((await page.locator(".cl-split-diff").innerText()).includes("尚未选择文件"), "Previous scope preview remained");
  });
  await page.locator(".cl-file-name").first().click();
  await page.evaluate(() => { window.__qaRefresh.fail = true; });
  await refresh.click();
  await waitForRefresh();
  await check("failed refresh reports the Git error", async () => {
    assert((await page.getByRole("status").allTextContents()).some(text => text.includes("QA Git status unavailable")), "Git error was swallowed");
  });
  await page.evaluate(() => Object.assign(window.__qaRefresh, { fail: false, clean: true }));
  await refresh.click();
  await waitForRefresh();
  await check("disappeared files clear the list and old preview", async () => {
    assert(await page.locator(".cl-file-name").count() === 0, "Old file list remained");
    assert((await page.locator(".cl-split-diff").innerText()).includes("尚未选择文件"), "Old preview remained");
  });
  if (errors.length) failures.push(...errors);
  if (failures.length) throw new Error(JSON.stringify({ checks, failures }));
  return { checks };
}
