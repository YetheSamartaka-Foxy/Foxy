# Localization Quality Reference

Load this reference only when a Foxy locale task needs quality guidance beyond the
main workflow.

## Practical Rules

- Add or inspect context for short labels, commands, and strings with placeholders.
  Microsoft's globalization guidance calls out UI location, usage, conditions, and
  placeholder examples as useful translator context:
  https://learn.microsoft.com/en-us/globalization/internationalization/contextual-metadata
- Prefer complete localizable strings over fragments. Microsoft warns that composing
  sentences from string fragments and variables can break word order, punctuation,
  articles, and grammar in other languages:
  https://learn.microsoft.com/en-us/globalization/internationalization/message-formatting
- Preserve named placeholders exactly, but allow their position to change. Named
  placeholders are clearer to translators and support more natural word order:
  https://learn.microsoft.com/en-us/globalization/internationalization/message-formatting
- Use UTF-8 and validate content. W3C internationalization quick tips recommend
  Unicode/UTF-8 and validation for multilingual content:
  https://www.w3.org/International/quicktips/index
- Keep variables and trademarks stable. Mozilla's localization style guide says
  variables should not be translated and trademarks should stay in their original
  wording:
  https://mozilla-l10n.github.io/styleguides/mozilla_general/

## Foxy context examples

| English key or group | Meaning in Foxy | Where to verify |
|---|---|---|
| `Logging`, `Log`, `Logs` | Software event recording, a log, or log files. | [Diagnostics](../../../src/ui/views/main/memory_diagnostics.rs), [storage notice](../../../src/ui/app/runtime/storage_notice.rs) |
| `Run now`, `Wed`, `Sat`, `Sun` | Execute a scheduled job now, and the labels for Wednesday, Saturday, and Sunday. | [Scheduling settings](../../../src/ui/views/settings/scheduling.rs) |
| `Update mod name`, `Update mod status` | Font controls for the mod name and status shown on the update screen. | [Customization](../../../src/ui/views/settings/customization.rs) |
| `Committed`, `Reserved`, `Largest committed bucket` | Memory with guaranteed backing, reserved address space, and the largest category of committed memory. | [Memory diagnostics](../../../src/ui/views/main/memory_diagnostics.rs) |
| `Kind`, `Permit wait`, `Light rate` | Benchmark metric type, time waiting for a concurrency slot, and the reference rate, which can be measured or nominal. | [Benchmark metrics](../../../src/core/benchmarks/sol.rs), [benchmark details](../../../src/ui/views/settings/benchmarks/detail.rs) |
| `Editor Missions`, `Writing share bundle` | Missions from the Arma editor, and the status shown while exporting a bundle for sharing. | [Mission cards](../../../src/ui/views/repository/mission_cards.rs), [Workshop tasks](../../../src/ui/views/workshop/tasks.rs) |
| `Remove folder`, `Delete folder` | Drop a configured path from a list, or delete a virtual folder that groups repositories. The confirmation explains which records and files are affected. | [Settings tools](../../../src/ui/views/settings/tools.rs), [repository modals](../../../src/ui/views/repository/modals.rs) |

Use nearby interactions to resolve ambiguities. For example, `Shut down now` immediately turns off the PC, while `Close now` exits Foxy. For a multi-line warning, preserve the line break in its value and verify the decoded key against the lookup argument. In JSON, `\n` decodes to a newline and `\\n` decodes to a literal backslash followed by `n`.
