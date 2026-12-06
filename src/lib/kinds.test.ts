import assert from "node:assert/strict";
import test from "node:test";
import secretNameRules from "./secretNames.json" with { type: "json" };
import { looksSecret, mustBeSecret } from "./kinds.ts";

test("shared secret name vectors match in TypeScript", () => {
  const ruleEntries = [
    secretNameRules.substrings,
    secretNameRules.suffixes,
    secretNameRules.exact,
    secretNameRules.words,
  ];
  for (const entries of ruleEntries) {
    for (const entry of entries) {
      assert.notEqual(entry, "", "secret-name rule entries must not be empty");
      assert.equal(entry, entry.toLowerCase(), `secret-name rule must be lowercase: ${entry}`);
    }
  }

  for (const name of secretNameRules.vectors.secret) {
    assert.equal(looksSecret(name), true, `expected secret: ${name}`);
    assert.equal(mustBeSecret("env", name), true, `expected required secret: ${name}`);
  }
  for (const name of secretNameRules.vectors.plain) {
    assert.equal(looksSecret(name), false, `expected plain: ${name}`);
    assert.equal(mustBeSecret("env", name), false, `expected plain field: ${name}`);
  }
  assert.equal(looksSecret("connection_url"), false);
  assert.equal(mustBeSecret("database", "connection_url"), true);
});
