#!/usr/bin/env node
// T8 acceptance check for the tools subsystem (+ the permission level,
// S14 inline approvals, S15 move/delete/run_command, S16 DSML).
//
// Drives the pure Rust-core functions through `cargo test` (all suites,
// tempdir-only — never real app dirs, HOME or the real trash), asserts
// that the acceptance tests actually RAN and passed (a filtered or
// renamed test must not silently drop coverage), and then asserts the audit
// log JSONL format through the REAL append() code path: the Rust test
// `audit_fixture_written_when_env_set` writes a realistic sample into the
// temp dir this script hands over via NAN_DESKTOP_T8_AUDIT_FIXTURE_DIR.
// The sample includes a content canary that must never appear in the file.
//
// Exit 0 = pass. Any failure exits non-zero.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));
const cargoDir = join(repoRoot, "src-tauri");
const SUITE_LIMIT_MS = 11 * 60_000;

const ALLOWED_EVENTS = new Set([
  "propose",
  "approve",
  "deny",
  "execute",
  "grant_add",
  "grant_revoke",
  "settings",
]);
const ALLOWED_OUTCOMES = new Set(["ok", "rejected", "error", "ignored", "asked"]);
// Tool kinds plus the settings/grant/permission pseudo-actions.
const ALLOWED_ACTIONS = new Set([
  "read_file",
  "list_files",
  "write_file",
  "replace_file",
  "run_command",
  "move_path",
  "delete_path",
  "save_image",
  "grant",
  "permission_level",
  "allow_in_chat",
  "unknown",
]);
// Acceptance tests that must run and pass (exact match on the
// `test <path> ... ok` lines of cargo's output).
const REQUIRED_TESTS = [
  // The permission level: the decision table, the stored level and its
  // one-shot migration, routing by risk, Full access and its limits
  "permissions::decide::tests::every_cell_of_the_decision_table_holds",
  "permissions::level::tests::levels_round_trip_and_parse_strictly",
  "tools::grants::tests::new_stores_start_at_automatic",
  "permissions::store::tests::every_old_store_is_moved_to_automatic_once_and_an_explicit_choice_sticks",
  "tools::grants::tests::the_dropped_fields_are_read_but_never_written_back",
  "permissions::store::tests::an_unknown_level_loads_as_ask_with_or_without_the_marker",
  "tools::tests::every_level_routes_file_actions_by_their_risk",
  "tools::tests::full_access_runs_every_covered_action_without_a_prompt",
  "tools::tests::full_access_never_unlocks_the_deny_list_or_protected_targets",
  "permissions::commands::tests::full_access_accepted_after_an_account_switch_is_refused",
  "permissions::commands::tests::a_second_full_request_while_the_dialog_is_open_opens_no_dialog",
  "browser::mock_backend::core_gates::a_login_submit_asks_even_in_full_access_and_runs_only_after_a_yes",
  // The computer-wide grant under the level
  "tools::tests::computer_wide_at_the_ask_level_uses_the_native_dialog_for_changes",
  "tools::tests::computer_wide_runs_without_a_prompt_when_the_level_allows",
  "tools::tests::computer_wide_never_unlocks_the_app_data_or_the_deny_list",
  // "Allow in this chat"
  "tools::tests::an_allow_in_this_chat_runs_the_same_class_on_the_same_folder_in_that_chat_only",
  // S14 inline approvals
  "tools::tests::the_ask_level_prompts_inline_and_a_deny_executes_nothing",
  "tools::approvals::tests::renderer_cannot_answer_an_id_the_core_never_created",
  "tools::approvals::tests::a_grant_resolves_the_waiting_request_once",
  "tools::approvals::tests::dropping_the_ticket_withdraws_the_request",
  // S15 tools
  "tools::tests::move_path_renames_and_overwrites_only_when_asked",
  "tools::tests::move_path_keeps_both_ends_inside_granted_scope",
  "tools::tests::delete_path_removes_files_and_folders_and_states_permanence",
  "tools::tests::run_command_on_by_default_and_refused_when_switched_off",
  "tools::grants::tests::pre_promotion_store_is_migrated_on_once_and_explicit_off_sticks",
  "tools::grants::tests::removal_of_roots_home_app_data_and_sensitive_dirs_is_refused",
  // S16 DSML
  "tool_markup::tests::leaked_l18_sample_becomes_a_tool_call_and_no_dsml_reaches_content",
  "tool_markup::tests::leaked_sample_split_at_every_byte_boundary_still_parses",
  "chat::tests::leaked_dsml_in_streamed_content_becomes_a_tool_call_never_text",
  "chat::tests::openai_tool_call_deltas_still_win_over_content_markup",
  // S24 voice parked
  "tests::voice_ui_is_parked_by_default",
  // S21 preview pane backends
  "preview::tests::reads_a_file_inside_the_grant_as_exact_base64",
  "preview::tests::refuses_files_outside_every_grant_and_profiles_without_grants",
  "preview::tests::refuses_the_sensitive_deny_list_even_inside_a_grant",
  "preview::tests::refuses_the_protected_app_data_folder",
  "preview::tests::refuses_files_over_the_8_mib_cap",
  "preview::tests::success_returns_the_page_and_speaks_the_wire_contract",
  "preview::tests::failures_map_to_typed_kinds",
  "preview::tests::no_key_material_or_page_content_leaks_into_errors_or_replies",
  // Image endpoint path (base already ends in /v1)
  "images::tests::generation_url_is_the_desktop_route_on_both_tenants",
  // Round 3: act-don't-narrate, produced files as chips, generate_image tool
  "tools::tests::run_command_cwd_that_is_a_file_is_refused",
  "tools::tests::file_writes_report_the_produced_file",
  "chat::tests::system_prompt_always_carries_the_working_rules",
  "chat::tests::tool_outcomes_tell_the_model_which_files_landed_where",
  "chat::tests::web_search_is_always_offered_file_tools_only_with_a_workspace",
  "chat::tests::tool_round_budget_fits_real_multi_step_tasks",
  "chat_store::tests::artifacts_roundtrip_clear_and_tolerate_corrupt_json",
  "images::tests::generate_image_args_default_the_size_and_reject_an_empty_prompt",
  "images::tests::generate_image_results_tell_the_model_it_is_shown_and_quota_is_final",
  // Round 4: the live url reply shape, credential-free download, E2E wire
  "images::tests::the_production_request_path_uses_the_compiled_in_base_unchanged",
  "images::tests::https_url_reply_is_the_live_community_shape",
  "images::tests::non_https_url_replies_are_protocol_and_never_fetched",
  "images::tests::download_returns_the_exact_bytes_on_200",
  "images::tests::download_non_200_is_protocol",
  "images::tests::download_over_20_mib_is_decode_with_or_without_content_length",
  "images::tests::production_download_refuses_plain_http_without_any_connection",
  "images::tests::download_follows_at_most_three_redirects",
  "images::tests::e2e_url_reply_is_downloaded_and_no_authorization_reaches_the_storage_host",
  "images::tests::e2e_no_authorization_reaches_the_storage_host_across_redirects",
  "images::tests::e2e_generate_image_tool_call_lands_as_an_inline_image_artifact",
  "images::tests::e2e_b64_reply_still_works_and_errors_classify",
  "images::tests::e2e_production_mode_refuses_a_plain_http_url_reply",
  "chat_store::tests::memory_sync_overwrite_keeps_the_artifacts_of_replies_still_present",
  // Round 6: generate_image save_path, the user's Save as…, orphan sweep
  "tools::tests::save_image_in_automatic_copies_without_a_prompt",
  "tools::tests::save_image_at_the_ask_level_shows_the_destination_and_a_deny_saves_nothing",
  "tools::tests::save_image_honors_the_deny_list_and_protected_targets",
  "tools::tests::save_image_outside_every_grant_falls_back_to_the_session_temp_folder",
  "tools::tests::save_image_is_core_built_only_and_copies_only_generated_images",
  "images::tests::generate_image_offers_an_optional_save_path",
  "images::tests::no_save_path_keeps_the_tool_result_unchanged",
  "images::tests::save_as_copies_only_images_this_app_generated",
  "images::tests::sweep_deletes_old_orphans_and_keeps_referenced_and_fresh_images",
  "images::tests::sweep_never_deletes_when_the_store_is_missing_or_corrupted",
  "images::tests::sweep_survives_unparsable_artifacts_json",
  "chat::tests::system_prompt_mentions_save_path_only_works_in_working_folders",
];
// Unix-only acceptance tests (symlinks / sh): required where they can run.
if (process.platform !== "win32") {
  REQUIRED_TESTS.push(
    "tools::tests::move_path_and_delete_path_are_symlink_safe",
    "tools::tests::run_command_asks_only_at_the_ask_level",
    "tools::trash::tests::files_and_folders_land_in_the_trash_and_nothing_is_lost",
    "preview::tests::never_follows_symlinks",
    // Round 3 wire-style: `mkdir -p X && cd X && …` in one call
    "tools::tests::run_command_one_shot_mkdir_cd_succeeds_when_cwd_is_the_new_folder",
    "tools::tests::run_command_one_shot_mkdir_cd_succeeds_from_the_parent",
    "tools::tests::run_command_missing_cwd_behind_a_dangling_symlink_is_refused",
    "tools::tests::run_command_reports_only_the_files_it_produced",
  );
}
const ALLOWED_KEYS = new Set(["ts", "event", "action", "outcome", "grant_id", "profile_id", "detail"]);
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;
// The canary content written by the Rust fixture test: proof that file
// contents never reach the audit log.
const CANARY = "TOP-SECRET-CANARY-CONTENT";

/** Ends with an error once everything written before is out: on macOS and Linux
 *  `process.exit` drops what a pipe has not taken yet. */
async function fail(message) {
  await new Promise((written) => process.stderr.write(`t8-check: FAIL — ${message}\n`, written));
  process.exit(1);
}

// ---------------------------------------------------------------- cargo test

const cargoPath = process.env.CARGO ?? "cargo";
const env = {
  ...process.env,
  PATH: `${process.env.HOME ?? ""}/.cargo/bin:${process.env.PATH ?? ""}`,
};

console.log("t8-check: running cargo test (all suites) …");
// A pass takes ten minutes on the slowest runner. A test that never ends has to
// be named here: the job's own limit would cut this script with nothing shown.
const cargo = spawnSync(cargoPath, ["test"], {
  cwd: cargoDir,
  env,
  encoding: "utf8",
  timeout: SUITE_LIMIT_MS,
});
if (cargo.error?.code === "ETIMEDOUT") {
  console.error(cargo.stdout);
  console.error(cargo.stderr);
  await fail(`cargo test did not finish in ${SUITE_LIMIT_MS / 60_000} minutes; the output above names the tests that did`);
}
if (cargo.error) {
  await fail(`cannot run cargo (${cargoPath}): ${cargo.error.message}`);
}
if (cargo.status !== 0) {
  console.error(cargo.stdout);
  console.error(cargo.stderr);
  await fail(`cargo test exited with status ${cargo.status}`);
}
const summaries = cargo.stdout.split("\n").filter((line) => line.startsWith("test result: "));
let totalPassed = 0;
for (const line of summaries) {
  const match = /(\d+) passed/.exec(line);
  if (match) totalPassed += Number(match[1]);
}
console.log(`t8-check: ${summaries.length} suites, ${totalPassed} tests passed`);

const passedTests = new Set(
  cargo.stdout
    .split("\n")
    .map((line) => /^test (\S+) \.\.\. ok$/.exec(line.trim()))
    .filter(Boolean)
    .map((match) => match[1]),
);
for (const required of REQUIRED_TESTS) {
  if (!passedTests.has(required)) await fail(`required acceptance test did not run/pass: ${required}`);
}
console.log(`t8-check: ${REQUIRED_TESTS.length} acceptance tests ran and passed`);

// ------------------------------------------------------------ audit fixture

const fixtureDir = mkdtempSync(join(tmpdir(), "nan-desktop-t8-"));
let raw;
try {
  console.log("t8-check: writing audit fixture through the Rust append() path …");
  const withFixture = spawnSync(cargoPath, ["test", "tools::audit::tests::audit_fixture_written_when_env_set"], {
    cwd: cargoDir,
    env: { ...env, NAN_DESKTOP_T8_AUDIT_FIXTURE_DIR: fixtureDir },
    encoding: "utf8",
  });
  if (withFixture.status !== 0) {
    console.error(withFixture.stdout);
    console.error(withFixture.stderr);
    await fail("audit fixture cargo test failed");
  }
  raw = readFileSync(join(fixtureDir, "tools-audit.log"), "utf8");
} finally {
  rmSync(fixtureDir, { recursive: true, force: true });
}

const lines = raw.split("\n").filter((line) => line.trim().length > 0);
if (lines.length === 0) await fail("audit fixture file is empty");

const seenEvents = new Set();
for (const [index, line] of lines.entries()) {
  let entry;
  try {
    entry = JSON.parse(line);
  } catch (err) {
    await fail(`line ${index + 1} is not valid JSON: ${err.message}`);
  }
  for (const key of Object.keys(entry)) {
    if (!ALLOWED_KEYS.has(key)) await fail(`line ${index + 1} has unexpected key "${key}"`);
  }
  for (const required of ["ts", "event", "action", "outcome"]) {
    if (typeof entry[required] !== "string" || entry[required].length === 0) {
      await fail(`line ${index + 1} is missing a non-empty "${required}"`);
    }
  }
  if (!RFC3339.test(entry.ts)) await fail(`line ${index + 1} ts is not RFC3339 UTC: ${entry.ts}`);
  if (!ALLOWED_EVENTS.has(entry.event)) await fail(`line ${index + 1} unknown event "${entry.event}"`);
  if (!ALLOWED_OUTCOMES.has(entry.outcome)) await fail(`line ${index + 1} unknown outcome "${entry.outcome}"`);
  if (!ALLOWED_ACTIONS.has(entry.action)) await fail(`line ${index + 1} unknown action "${entry.action}"`);
  seenEvents.add(entry.event);
}

for (const requiredEvent of ["propose", "approve", "execute", "deny", "settings"]) {
  if (!seenEvents.has(requiredEvent)) await fail(`fixture is missing the "${requiredEvent}" event`);
}

if (raw.includes(CANARY)) {
  await fail("audit log contains file CONTENTS (canary leaked) — audit must store paths/summaries only");
}

console.log(
  `t8-check: audit schema OK (${lines.length} lines, events: ${[...seenEvents].sort().join(", ")}) — no content leakage`,
);
console.log("t8-check: PASS");
