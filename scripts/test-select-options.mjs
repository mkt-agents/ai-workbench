import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { buildSync } from "esbuild";
import { createElement as h, Fragment } from "react";

const require = createRequire(import.meta.url);
const { outputFiles } = buildSync({ entryPoints: ["src/lib/selectOptions.ts"], bundle: true, platform: "node", format: "cjs", write: false, external: ["react"] });
const module = { exports: {} };
new Function("module", "exports", "require", outputFiles[0].text)(module, module.exports, require);
const { readSelectOptions } = module.exports;
const groups = readSelectOptions([
  h("option", { value: "" }, "Follow default"),
  false,
  h(Fragment, null, h("option", null, "Implicit value")),
  h("optgroup", { label: "Available" }, [h("option", { key: "zero", value: 0 }, "Zero"), h("option", { key: "off", value: "off", disabled: true }, "Unavailable")]),
  h("optgroup", { label: "Offline", disabled: true }, h("option", { value: "remote" }, "Remote")),
  h("option", { value: "last" }, ["Last ", 2]),
]);
assert.deepEqual(groups.map((g) => g.label), ["", "Available", "Offline", ""]);
const options = groups.flatMap((g) => g.options);
assert.deepEqual(options.map((o) => o.value), ["", "Implicit value", "0", "off", "remote", "last"]);
assert.equal(options.at(-1).label, "Last 2");
assert.equal(options.find((o) => o.value === "off").disabled, true);
assert.equal(options.find((o) => o.value === "remote").disabled, true);
assert.equal(readSelectOptions(null).length, 0);
console.log("Select options: nested children, implicit/numeric/empty values, order and disabled groups passed");
