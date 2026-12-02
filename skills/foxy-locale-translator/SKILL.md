---
name: foxy-locale-translator
description: "Translate Foxy locales from en.json in app context, review semantic accuracy and fallback coverage, and validate keys, placeholders, plurals, and UTF-8. Use for localization, one-off translation audits, and locale-checker changes."
---

# Foxy Locale Translator

Use this skill for Foxy locale JSON work. Keep the main workflow deterministic, then use
target-language judgment for natural UI wording.

## Choose the review scope

- For new or changed translations, establish the app context before translating each affected feature. Review the changed values in that context before running the checker.
- For a one-off review of existing translations, use the [contextual audit workflow](references/contextual-audit.md). Include populated strings that can pass strict coverage and still mislead users.
- For missing keys or exact-English fallbacks, use the coverage checks below and translate confirmed gaps in app context. Retain valid shared terms.

## Workflow

1. Load the repo instructions first: root `AGENTS.md`, `conventions/i18n_CONVENTIONS.md`, and `tools/AGENTS.md` if the checker changes.
2. Read the English **value** in `src/ui/locales/en.json`, even when its lookup key resembles display text. Check the current value for changes under a stable key. Update English only for ordinary UI copy work unless the user requests non-English localization.
3. Use the context steps below to translate from the English value into each requested locale. Use nearby target-language strings for established terminology.
4. Preserve placeholders exactly, including braces and names such as `{name}`, `{path}`, `{count}`, and `{size}`.
5. Keep product and technical names unchanged where appropriate: Arma 3, Arma Reforger, Total War: WARHAMMER III, Steam, Steam Workshop, GitHub, BLAKE3, MD5, Foxy, Swifty, TeamSpeak 3, TS3, WGPU, Glow.
6. Use a changed-key file for the coverage gate when every bundled non-English locale must have a different value from English for each listed key. Use one exact lookup key per line and write an actual line break as the two characters `\n`. For a subset of locales or keys with valid English matches in some locales, audit the changed locale/key pairs against the Git baseline.
7. For multi-locale batches, prepare a UTF-8 JSON translation map and apply it with the `locale-apply` binary in `tools/i18n-checker/` instead of hand-building a large patch. This avoids brittle context matching when existing locale files contain mojibake or other old encoding damage.
8. Avoid regex-only edits for serialized JSON keys containing escapes. Prefer parser-based edits, then write back only changed values or do exact line replacement against the serialized key text.
9. Preserve existing formatting and line endings where possible. Full JSON reserialization can create large noisy diffs; if a parser rewrite is useful for computing values, reconstruct edits onto the original file text before finalizing.
10. PowerShell console rendering may show `?` or mojibake while the file is valid UTF-8. Inspect parsed values or escaped JSON when uncertain.
11. Do not paste translated non-ASCII strings through PowerShell here-strings, `Set-Content`, or ad hoc shell write paths unless the full UTF-8 path is proven. These paths can silently replace unsupported characters with literal `?` in the file. Prefer `apply_patch` for targeted edits, or a checked UTF-8 JSON batch applied with the Rust `locale-apply` binary. Never write Python or other scripting-language helpers for locale work; extend `tools/i18n-checker/` instead.

## Translate in app context

- For short, ambiguous, technical, destructive, or placeholder-heavy strings, inspect the Rust call site and surrounding UI or Help text. Identify the screen or feature, the text's role, the action or state it describes, and what each placeholder represents. Follow enum labels and key arrays to the code that renders them. Group related strings by feature and give each translation batch this context.
- Check the real behavior behind contrasting actions and states. A folder removed from a settings list stays on disk. A PC shutdown and a Foxy exit need distinct labels. A recovery confirmation must preserve the scope of deletion, what is kept, and which action continues or cancels.
- Keep terminology consistent across a screen's labels, statuses, tooltips, and Help. Review context-sensitive phrases together when an English value changes or a mistranslation repeats. Read the [Foxy examples](references/localization-quality.md#foxy-context-examples) for recurring ambiguities.
- If callers use the same key for meanings that require different translations, identify the call sites and report the need for distinct keys. When a lookup fails, compare the decoded JSON key with the Rust string passed to i18n. A newline and the literal characters backslash and `n` are different at runtime.
- Before applying a batch, read the proposed values against the English meaning and the surrounding UI. Check verb versus noun, action versus status, and direction of change. Preserve negation, conditions, numbers, units, and the intended line breaks. Review short labels for fit and consequential dialogs for clarity.

## Translation Quality Rules

- Translate values, not JSON keys. Keys are lookup IDs and may intentionally remain English.
- Preserve every placeholder token exactly, but move placeholders when target-language grammar requires it.
- When using machine translation, protect placeholders and product/technical terms before translation, then audit the result. Machine translation may translate placeholder names (`{name}` -> `{nombre}`) or leak protection tokens into output.
- Check every changed non-English value for literal `?` replacements after writing. A passing JSON parse or i18n key-coverage check does not prove the translated characters survived encoding.
- Keep one complete thought per translated value. Avoid literal word-by-word translations that read like concatenated UI fragments.
- Use target-language punctuation and spacing naturally. Do not assume English full stops, colon spacing, percent spacing, or sentence order fits every locale.
- Keep destructive action text direct and unambiguous. Match the severity of English without softening warnings such as delete, remove, reset, force, overwrite, or cleanup.
- Do not translate trademarks or product names. Decline or inflect them only when unavoidable for grammar and UI clarity.
- Keep command-line switches, file names, units, protocol names, and code identifiers exact unless the source intentionally localizes them. Examples: `-profiles`, `mission.sqm`, `Mb/s`, `egui`, `WGPU`, `Glow`.
- For plural or count-related strings, verify the suffixed keys used by `plural_category` and the base fallback in `src/ui/i18n.rs`.

The [localization quality reference](references/localization-quality.md) also contains source links on contextual metadata, message formatting, and encoding.

## Validation

For a batch of new or changed keys, write translations to a temporary UTF-8 JSON file shaped like:

```json
{
  "de": {
    "English key from en.json": "German value"
  },
  "pt-BR": {
    "English key from en.json": "Brazilian Portuguese value"
  }
}
```

Then apply it from the repository root:

```powershell
cargo run --manifest-path tools/i18n-checker/Cargo.toml --bin locale-apply -- --repo . --translations translations.json --keys-out changed-keys.txt
```

Use `--after-key "Existing en.json key"` when adding missing keys and the nearest previous `en.json` key is not already present in the target locale. Use `--allow-question-mark` only after manually confirming every literal `?` in changed values is intentional.

Always run:

```powershell
cargo run --manifest-path tools/i18n-checker/Cargo.toml -- --strict
```

For keys that should have different values from English in every non-English locale, also run:

```powershell
cargo run --manifest-path tools/i18n-checker/Cargo.toml -- --strict --require-translated-key-file changed-keys.txt
```

`--require-translated-key-file` fails when any listed key still has the exact English value in a non-English locale, and makes placeholder mismatches on those keys blocking. This targeted check avoids false positives from legitimate unchanged values such as product names and placeholders. Mismatches on keys outside the file are printed as `[?] PLACEHOLDER` warnings; `--strict-placeholders` promotes them to errors.

For translated batches containing non-ASCII text, also scan the listed keys for literal `?` values before handoff; investigate every hit unless the question mark is intentionally part of the translation.

For selective corrections, contextual audits, and exact-English fallback cleanup, validate the changed pairs:

```powershell
cargo run --manifest-path tools/i18n-checker/Cargo.toml -- --audit-changed-since HEAD
```

Pass `--audit-allow-english-key-file <path>` to exempt keys that are legitimately identical to English.

This catches placeholder mismatches and changed values that still equal `en.json` without requiring every locale for the same key to change.

Report checker results separately from semantic review. Coverage and placeholder checks can pass for fluent text that has the wrong meaning or a key that no caller uses.

## Editing Notes

- Preserve existing key order unless there is a deliberate reason to reorder.
- Keep diffs value-only when possible; avoid formatter churn from indentation, key order, or CRLF/LF changes.
- Remove duplicate top-level JSON keys by keeping the last occurrence, because `serde_json` uses the last value at runtime.
- After translation edits, run `git diff --check`. CRLF-to-LF warnings for locale JSON files are informational unless the repo explicitly requires CRLF.
