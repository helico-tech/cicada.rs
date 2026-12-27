//! The S1–S10 store conformance suite every backend runs: the in-memory store (on a virtual and on the real clock),
//! SQLite (likewise) and, when `CICADA_PG_URL` is set, PostgreSQL.
//!
//! A backend implements [`FixtureFactory`] (a fresh [`StoreFixture`] per case, and the suite's unit of time) and runs
//! every case with one macro call in its module:
//!
//! ```ignore
//! struct Sqlite;
//!
//! #[async_trait::async_trait]
//! impl FixtureFactory for Sqlite {
//!     type Fixture = SqliteFixture;
//!     async fn create(&self, retention: Duration) -> SqliteFixture { SqliteFixture::open(retention).await }
//! }
//!
//! store_conformance_tests!(Sqlite);
//! ```
//!
//! The macro expands to one `#[test]` per case, named after the case; to run the suite twice for one backend (e.g. on
//! a virtual and on the real clock), call it in two modules. Each test runs on its own multi-threaded tokio runtime,
//! so the concurrency cases run their peers in parallel. Every case is also an `async fn` in [`cases`], generic over
//! the factory, for running a single case by hand. Cases that need a capability the fixture lacks (a virtual clock,
//! reopening, stepping the clock back) print `skipped: <reason>` and pass.
//!
//! On the real clock a case waits in ticks and assumes that its calls take less than one. A case that fails after they
//! took more runs again with a longer tick, on a fresh fixture ([`store_test_with`]); any other failure is final. So a
//! case takes every duration that depends on the clock from [`Env::ticks`] and [`Env::ttl`], and waits only with
//! [`Env::advance`] and its like. A lease that must only hold is a [`LONG_LEASE`].

#![allow(dead_code)]

/// Asserts that `$value` matches `$pattern`.
macro_rules! assert_matches {
    ($value:expr, $pattern:pat $(, $($message:tt)+)?) => {{
        let value = $value;
        assert!(
            matches!(value, $pattern),
            "expected {}, got {:?}{}",
            stringify!($pattern),
            value,
            String::new() $(+ ": " + &format!($($message)+))?
        );
    }};
}

/// Asserts that `$value` matches `$pattern` and evaluates to `$binding` (bound by the pattern).
macro_rules! expect_matches {
    ($value:expr, $pattern:pat => $binding:expr $(, $($message:tt)+)?) => {{
        match $value {
            $pattern => $binding,
            value => panic!(
                "expected {}, got {:?}{}",
                stringify!($pattern),
                value,
                String::new() $(+ ": " + &format!($($message)+))?
            ),
        }
    }};
}

mod bulk_actors;
mod chain;
mod changes;
mod children;
mod control;
mod create_on_send;
mod env;
mod filters;
mod fixture;
mod label_filter;
mod labels;
mod last_turn;
mod lost_claims;
mod next_turns;
mod operator;
mod placement;
mod projections;
mod replace_state;
mod reschedule;
mod retention;
mod retry;
mod robustness;
mod s1_to_s10;
mod stats;
mod turn_cancel;
mod type_versions;
mod watch_existing;
mod watches;

pub use env::*;
pub(crate) use filters::{OLD_EPOCH, older_claims_have_no_start};
pub use fixture::{FixtureFactory, StoreFixture};

/// Every case of the suite, as an `async fn`, one module per suite.
pub mod cases {
    pub use super::bulk_actors::*;
    pub use super::chain::*;
    pub use super::changes::*;
    pub use super::children::*;
    pub use super::control::*;
    pub use super::create_on_send::*;
    pub use super::filters::*;
    pub use super::label_filter::*;
    pub use super::labels::*;
    pub use super::last_turn::*;
    pub use super::lost_claims::*;
    pub use super::next_turns::*;
    pub use super::operator::*;
    pub use super::placement::*;
    pub use super::projections::*;
    pub use super::replace_state::*;
    pub use super::reschedule::*;
    pub use super::retention::*;
    pub use super::retry::*;
    pub use super::robustness::*;
    pub use super::s1_to_s10::*;
    pub use super::stats::*;
    pub use super::turn_cancel::*;
    pub use super::type_versions::*;
    pub use super::watch_existing::*;
    pub use super::watches::*;
}

/// The runtime of one generated test.
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("a tokio runtime")
}

/// Calls `$callback!($($args)* ; <every case name>)`. The one list of cases: the generated tests and [`CASES`] come
/// from it.
macro_rules! for_each_case {
    ($callback:ident ! ($($args:tt)*)) => {
        $callback!($($args)* ;
            // create_on_send.rs
            create_on_send_creates_the_absent_instance_and_delivers,
            create_on_send_a_delayed_send_creates_at_once,
            create_on_send_concurrent_sends_create_one_instance_and_keep_every_message,
            create_on_send_a_repeated_id_creates_nothing_and_a_new_one_starts_a_new_life,
            create_on_send_a_refused_message_creates_nothing,
            create_on_send_a_commit_creates_the_targets_of_its_sends,
            create_on_send_a_commit_that_deletes_and_sends_starts_a_new_life,
            create_on_send_every_created_instance_has_a_life_of_its_own,
            create_on_send_commits_and_sends_race_to_one_instance,
            create_on_send_a_retry_creates_the_absent_instance,
            create_on_send_the_change_feed_reports_the_created_instance,
            // next_turns.rs
            next_turns_tell_what_waits_in_the_mailbox_of_each_instance,
            next_turns_tell_how_the_newest_message_ended,
            next_turns_leave_out_the_messages_of_another_instance,
            instances_get_many_returns_the_snapshots_get_returns_and_leaves_out_the_absent,
            // s1_to_s10.rs
            registry_register_is_idempotent_and_types_are_listed_by_name,
            registry_same_name_with_a_different_contract_hash_conflicts,
            registry_nodes_registering_the_same_contracts_concurrently_all_succeed,
            registry_nodes_registering_one_name_with_different_contracts_concurrently_admit_exactly_one,
            registry_remove_type_removes_an_unused_type_refuses_one_with_instances_and_reports_an_absent_one,
            registry_nodes_removing_one_type_concurrently_remove_it_once_and_a_racing_create_is_not_lost,
            instances_create_then_get_returns_the_initial_snapshot,
            instances_create_is_idempotent_and_leaves_the_existing_instance_untouched,
            instances_list_by_prefix_in_address_order_with_paging,
            instances_list_records_pages_like_list_with_the_snapshot_get_returns,
            instances_list_records_takes_the_prefix_literally_like_list,
            instances_delete_of_an_absent_instance_reports_absent,
            s1_acknowledged_writes_survive_a_restart,
            s2_commit_applies_state_creates_sends_and_outcome_together,
            s2_a_send_to_an_absent_instance_rejects_the_whole_commit_and_keeps_the_lease,
            s2_creates_are_applied_before_sends_in_one_commit,
            s2_a_send_reusing_a_message_id_rejects_the_commit,
            s2_delete_removes_the_instance_and_purges_its_whole_mailbox,
            s2_stop_removes_the_instance_and_purges_the_rest_of_its_mailbox,
            s2_a_failed_outcome_keeps_state_and_records_the_error_and_envelope,
            s3_every_read_sees_the_preceding_acknowledged_write,
            s3_concurrent_enqueues_to_one_instance_get_distinct_seqs_in_one_order,
            s3_concurrent_creates_of_one_instance_create_it_once,
            s3_a_page_of_records_sees_each_commit_whole_with_its_state_version_and_creates,
            s4_a_valid_lease_excludes_other_claims,
            s4_concurrent_claims_from_many_nodes_never_share_an_instance,
            s4_concurrent_claims_of_one_instance_yield_exactly_one_lease,
            s4_an_expired_lease_is_claimed_again_with_a_higher_epoch_and_attempt,
            s4_epochs_increase_with_every_claim_of_an_instance,
            s4_epochs_stay_monotonic_across_delete_and_re_create,
            s5_a_stale_epoch_cannot_commit_after_a_re_claim,
            s5_renew_succeeds_only_with_the_current_held_lease,
            s5_commit_after_release_or_a_second_commit_loses_the_lease,
            s5_racing_stale_and_current_commits_produce_exactly_one_outcome,
            s5_committing_a_message_other_than_the_claimed_one_is_a_programming_error,
            s6_only_the_head_message_is_claimed_one_turn_at_a_time,
            s6_equal_deliver_at_keeps_enqueue_order,
            s6_sends_from_one_turn_with_equal_deliver_at_keep_send_order,
            s6_a_message_is_never_claimed_before_its_deliver_at,
            s6_due_exactly_at_deliver_at_and_not_one_microsecond_earlier,
            s6_an_earlier_scheduled_message_overtakes_a_later_pending_one,
            s6_a_past_deliver_at_is_clamped_to_now_and_does_not_jump_the_queue,
            s6_due_ness_follows_the_new_head_after_commit_cancel_and_enqueue,
            s6_pending_lists_the_mailbox_in_delivery_order_across_pages,
            s6_pending_of_all_instances_by_prefix_instance_by_instance_in_delivery_order_across_pages,
            s7_message_ids_are_unique_across_pending_messages_and_retained_outcomes,
            s7_concurrent_enqueues_of_one_id_accept_exactly_one,
            s7_a_send_to_an_absent_instance_is_refused_and_does_not_consume_the_id,
            s7_cancel_ends_only_pending_messages,
            s7_cancelling_a_claimed_message_whose_lease_expired_fences_the_stale_turn,
            s7_release_expiry_and_lost_commits_keep_the_message_pending,
            s7_concurrent_workers_process_every_message_exactly_once_serially_and_in_order,
            s8_a_released_lease_is_claimable_again_at_once,
            s8_every_due_instance_is_eventually_claimed_under_small_limits,
            s8_claim_due_only_returns_the_requested_types,
            s8_next_due_at_reports_when_an_instance_becomes_claimable,
            s9_due_ness_delays_and_leases_are_judged_by_the_store_clock,
            s9_store_time_never_goes_backwards,
            s10_outcomes_are_retained_for_the_retention_period_then_removed,
            s10_a_message_id_can_be_reused_once_its_outcome_expired,
            s10_failures_are_listed_by_prefix_and_since_with_paging_within_retention,
            s10_outcomes_are_listed_by_status_prefix_and_since_with_paging_and_a_hidden_record_stays_out,
            s10_the_outcomes_of_one_address_are_listed_in_order_with_those_of_longer_addresses,
            s10_the_outcomes_of_one_actor_are_listed_without_those_of_longer_addresses,
            s10_outcomes_are_listed_newest_first_with_paging_also_several_of_one_time,
            stats_count_actors_and_pending_messages_under_a_prefix_and_find_the_oldest_due_one,
            // robustness.rs
            time_a_delivery_time_beyond_the_supported_range_is_refused_and_nothing_is_enqueued,
            time_the_latest_supported_delivery_time_is_stored_exactly_and_never_due,
            time_a_sub_microsecond_delivery_time_is_rounded_up_never_down,
            time_store_time_stays_monotonic_when_the_underlying_clock_steps_back,
            s4_a_lease_is_valid_strictly_before_lease_until_and_expired_at_it,
            s5_renew_and_commit_still_work_after_expiry_as_long_as_nobody_re_claimed,
            s5_a_renewal_never_shortens_a_held_lease_and_a_longer_one_extends_it,
            s5_a_shorter_renewal_still_reports_the_cancel_request_with_the_retained_expiry,
            s5_concurrent_shorter_and_longer_renewals_never_shorten_the_lease,
            s5_a_stale_renewal_leaves_a_newer_lease_and_an_expired_held_one_renews_from_now,
            commit_repeating_a_commit_that_already_applied_changes_nothing,
            s6_equal_deliver_at_keeps_enqueue_order_on_any_clock,
            g5_a_message_is_never_claimed_before_its_deliver_at_on_any_clock,
            s7_a_commit_and_a_concurrent_enqueue_racing_for_one_id_accept_exactly_one,
            s7_two_commits_racing_for_one_send_id_accept_exactly_one,
            s7_cancel_racing_a_commit_that_sends_the_same_id_never_loses_the_message,
            s3_a_commit_that_creates_and_sends_to_a_child_is_serialised_with_concurrent_writes_to_that_child,
            closed_after_close_every_operation_fails_as_unavailable,
            // reschedule.rs
            reschedule_the_same_message_stays_pending_with_its_failure_recorded_and_no_outcome,
            reschedule_the_message_queues_again_behind_due_messages_and_is_not_due_before_its_delay,
            reschedule_the_message_gets_exactly_one_final_outcome_carrying_its_failures,
            reschedule_is_fenced_by_epoch_like_any_commit,
            reschedule_is_atomic_with_the_commits_sends_and_creates_and_a_rejected_commit_applies_nothing,
            reschedule_a_rescheduled_message_can_be_cancelled,
            reschedule_delete_and_stop_purge_a_rescheduled_message,
            reschedule_the_id_stays_in_use_while_the_message_is_rescheduled,
            reschedule_failures_and_last_error_are_durable,
            retry_policy_stored_with_the_message_and_returned_everywhere_retained_in_the_outcome_envelope,
            retry_policy_survives_reschedule_and_reopen,
            // retention.rs
            stats_count_only_visible_failed_outcomes_under_a_prefix,
            stats_failed_count_respects_outcome_expiry_without_a_sweep,
            retention_the_policy_is_stored_with_the_message_and_kept_in_its_envelope_across_reschedule_and_reopen,
            retention_remove_on_done_hides_the_record_at_once_drops_its_content_and_keeps_it_a_duplicate,
            retention_a_removed_id_cannot_be_reused_by_a_commits_send,
            retention_remove_on_failed_hides_a_failure_from_failures_and_the_other_outcome_keeps_the_default,
            retention_cancelled_and_purged_messages_keep_the_store_default,
            retention_keep_for_a_time_shorter_than_the_store_retention,
            retention_keep_for_longer_than_the_store_retention,
            retention_keep_last_n_per_instance_and_outcome_leaving_other_policies_and_instances_alone,
            retention_the_sweep_keeps_hidden_records_as_duplicates_and_visible_ones_intact,
            // chain.rs
            chain_caused_by_is_stored_with_the_message_and_returned_everywhere_also_in_the_outcome_envelope,
            chain_caused_by_survives_reschedule_and_reopen,
            chain_caused_by_lists_one_level_of_pending_and_retained_visible_messages_in_id_order_across_pages,
            // filters.rs
            outcomes_are_listed_by_each_filter_with_pages_in_both_orders,
            outcomes_a_page_that_looked_at_its_bound_is_short_and_has_a_next,
            outcomes_have_the_node_and_the_start_of_the_turn_that_ended_them,
            outcomes_made_again_under_an_old_id_have_neither_mark,
            outcomes_and_messages_refuse_a_filter_that_nothing_can_match,
            messages_are_listed_by_each_filter_with_pages,
            messages_a_page_that_looked_at_its_bound_is_short_and_has_a_next,
            messages_overdue_are_the_next_of_each_actor_that_nobody_runs_the_longest_due_first,
            // turn_cancel.rs
            turn_cancel_pending_messages_of_the_instance_are_cancelled_in_the_commit_others_are_ignored,
            turn_cancel_a_cancelled_due_message_is_no_longer_claimed,
            turn_cancel_the_turns_own_message_cannot_be_cancelled_and_nothing_is_applied,
            turn_cancel_a_rejected_or_fenced_commit_cancels_nothing,
            turn_cancel_with_a_stop_the_cancelled_message_is_cancelled_and_the_rest_purged,
            // operator.rs
            registry_a_create_of_an_unregistered_type_is_refused_and_creates_nothing,
            registry_a_commit_creating_an_unregistered_type_is_rejected_applies_nothing_and_keeps_the_lease,
            registry_removing_a_type_racing_a_commit_that_creates_an_instance_of_it_leaves_no_orphan,
            nodes_a_heartbeat_upserts_the_row_with_store_time_and_nodes_are_listed_by_id,
            nodes_any_heartbeat_removes_rows_last_seen_more_than_a_day_ago,
            nodes_a_heartbeat_replaces_the_details_unicode_included_and_absent_ones_clear_them,
            nodes_a_heartbeat_writes_the_settings_as_given_and_absent_ones_clear_them,
            workers_a_record_upserts_the_row_with_store_time_and_workers_are_listed_by_id_apart_from_nodes,
            workers_a_record_replaces_what_the_worker_says_about_itself,
            workers_any_record_removes_rows_last_seen_more_than_a_day_ago_except_owners_of_a_valid_lease,
            turns_running_turns_are_valid_leases_by_node_and_prefix_in_address_order_across_pages,
            turns_a_cancel_request_is_recorded_only_under_a_valid_lease_and_reported_only_for_its_epoch,
            turns_a_request_made_for_an_earlier_epoch_has_no_effect_on_a_later_turn,
            turns_a_cancelled_commit_is_fenced_by_its_epoch_and_moves_the_mailbox_on,
            pause_a_paused_actor_is_not_claimed_and_keeps_queueing_until_resumed,
            pause_a_running_turn_of_a_paused_actor_finishes_and_other_actors_are_unaffected,
            pause_and_purge_of_an_unknown_instance_report_it,
            pause_of_a_type_holds_every_actor_of_it_also_one_created_later_and_no_other_type,
            pause_of_a_type_lets_a_running_turn_finish_and_leaves_the_flag_of_each_actor,
            pause_of_a_type_outlives_a_new_contract_and_ends_with_the_type,
            purge_gives_purged_to_pending_messages_keeps_the_running_one_and_the_instance,
            purge_of_a_message_whose_lease_expired_fences_the_stale_turn,
            deliver_now_makes_a_delayed_message_due_at_once_with_a_new_seq,
            deliver_now_refuses_running_finished_and_unknown_messages,
            deliver_now_keeps_the_message_order_after_an_enqueue_following_it,
            // retry.rs
            retry_a_filter_does_not_send_again_what_its_copy_ended_without_a_record,
            retry_a_marked_failure_leaves_the_unretried_listing_and_a_copy_that_failed_enters_it,
            retry_once_racing_from_many_nodes_sends_one_copy,
            retry_a_dismissal_marks_visible_failures_once_and_keeps_their_ids,
            retry_a_dismissed_failure_is_sent_again_by_its_id_only,
            retry_a_commit_marks_the_failures_it_sends_again,
            retry_dismissals_and_retries_racing_from_many_nodes_each_mark_once,
            retry_of_an_absent_instance_or_outcome_marks_and_sends_nothing,
            retry_the_copy_keeps_the_sender_and_all_that_was_sent_with_the_original,
            // children.rs
            children_a_commit_creates_a_child_of_the_committing_actor_and_other_creates_have_no_parent,
            children_are_listed_by_parent_in_address_order_with_paging_and_only_direct_ones,
            children_a_delete_removes_every_descendant_purges_their_mailboxes_and_reports_the_sum,
            children_a_stop_removes_the_tree_with_the_children_of_its_commit_and_purges_a_message_sent_to_one,
            children_a_stop_of_a_child_leaves_its_parent_and_its_siblings,
            children_a_child_create_of_an_independent_or_foreign_actor_or_of_itself_rejects_the_commit,
            children_creates_of_one_address_that_disagree_are_invalid_also_when_the_epoch_is_not_current,
            children_a_turn_that_runs_on_a_descendant_gets_lease_lost_and_its_message_is_purged,
            children_a_delete_racing_commits_that_create_children_leaves_no_orphan,
            children_a_delete_racing_a_send_up_the_tree_from_a_child_that_sorts_first_leaves_no_actor_of_the_tree,
            // watches.rs
            watches_a_commit_sets_and_removes_watches_of_its_actor_in_the_order_of_the_calls,
            watches_are_set_removed_and_listed_from_outside_with_both_filters_and_paging,
            watches_a_failed_commit_writes_one_failed_per_watcher_with_every_field_and_the_mark,
            watches_a_failed_commit_writes_the_cause_it_was_given,
            watches_a_failed_is_kept_by_the_failed_rule_of_the_retention_of_the_failed_message,
            watches_a_rescheduled_a_done_and_a_cancelled_commit_write_nothing,
            watches_a_type_prefix_matches_at_a_dot_and_every_type_matches_and_neither_is_told_of_a_removal,
            watches_a_stop_and_a_delete_write_one_stopped_per_watcher_of_each_removed_actor,
            watches_a_watcher_removed_in_the_same_transaction_gets_nothing_and_its_watches_are_gone,
            watches_removing_an_actor_removes_the_watches_it_holds_and_the_watches_on_it_stay,
            watches_a_notification_that_fails_writes_nothing_and_a_sender_cannot_mark_a_message,
            watches_the_notifications_of_one_event_are_numbered_in_order_one_per_watcher_and_actor,
            watches_an_actor_that_watches_itself_is_told_of_its_failures_and_gets_nothing_when_it_stops,
            watches_a_notification_whose_id_is_in_use_is_skipped_and_the_others_are_written,
            watches_a_watcher_that_does_not_exist_is_skipped_and_loses_all_its_watches,
            watches_a_delete_racing_a_send_from_a_watcher_that_sorts_first_ends_without_an_error,
            watches_a_watch_set_while_a_message_of_its_target_fails_ends_without_an_error,
            watches_the_failed_of_a_payload_at_the_depth_limit_is_written_and_claimed_whole,
            watches_numbers_in_a_state_a_payload_and_its_failed_are_read_back_exactly,
            // watch_existing.rs
            watch_existing_of_a_present_actor_sets_the_watch_and_a_later_delete_writes_one_stopped,
            watch_existing_of_an_absent_actor_writes_one_stopped_and_leaves_no_watch,
            watch_existing_of_a_type_or_without_set_is_invalid,
            watch_existing_with_a_delete_of_the_target_in_the_same_turn_writes_the_stopped_of_the_delete,
            watch_existing_of_an_actor_created_in_the_same_turn_writes_a_stopped,
            watch_existing_of_the_watcher_itself_sets_the_watch,
            watch_existing_applies_in_the_order_of_the_calls_and_two_calls_give_one_stopped,
            watch_existing_numbers_its_stopped_with_the_other_notifications_of_the_event,
            watch_existing_racing_a_delete_of_the_target_gives_exactly_one_stopped,
            // control.rs
            control_a_pause_a_resume_and_a_purge_by_a_commit_do_what_the_calls_from_outside_do_also_to_the_committing_actor,
            control_a_delete_by_a_commit_removes_the_actor_its_mailbox_and_its_descendants_and_voids_a_turn,
            control_a_commit_that_fails_or_is_rejected_applies_no_control_effect,
            control_an_effect_on_an_actor_that_is_not_there_does_nothing_and_a_send_to_a_deleted_actor_still_rejects,
            control_a_delete_of_an_ancestor_of_the_committing_actor_rejects_the_commit_and_removes_nothing,
            control_deletes_come_before_creates_creates_before_purges_pauses_and_resumes_and_those_before_sends,
            control_a_delete_with_a_purge_or_a_pause_of_the_same_actor_and_no_create_applies_the_delete,
            control_a_restart_of_an_actor_that_is_not_there_creates_it_and_writes_no_stopped,
            control_the_watches_of_the_commit_are_set_before_its_deletes,
            control_a_deleted_actors_watchers_read_deleted_with_by_and_caused_by_and_its_descendants_parent,
            control_several_removals_in_one_commit_give_each_actor_one_cause_and_a_watcher_created_again_has_nothing,
            control_a_commit_that_deletes_its_own_actor_or_pauses_and_resumes_one_actor_is_invalid,
            control_two_actors_that_restart_each_others_neighbours_while_a_third_sends_to_them_end_without_an_error,
            control_a_restart_of_an_actor_that_is_not_there_racing_a_create_ends_with_the_state_of_the_restart,
            control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field,
            control_a_descendant_of_a_deleted_actor_created_again_and_a_restart_in_a_stopping_turn,
            // lost_claims.rs
            lost_claims_a_lease_that_runs_out_and_is_replaced_counts_one_lost_claim,
            lost_claims_a_lease_that_ran_out_and_is_not_replaced_counts_nothing,
            lost_claims_a_release_is_not_counted_nor_a_release_with_an_old_epoch_or_a_second_one,
            lost_claims_a_release_with_an_old_epoch_leaves_the_newer_lease_as_it_is,
            lost_claims_a_committed_retry_is_not_counted_and_the_count_stays_over_it,
            lost_claims_a_commit_after_the_lease_ran_out_succeeds_and_counts_nothing,
            lost_claims_the_message_of_a_lost_claim_is_cancelled_or_purged_and_the_next_one_has_none,
            lost_claims_the_message_in_an_outcome_keeps_its_count,
            // bulk_actors.rs
            bulk_pause_holds_what_the_filter_takes_and_a_resume_releases_it,
            bulk_pause_by_addresses_skips_the_absent_and_counts_once,
            bulk_pause_stops_at_its_limit_and_goes_on_when_it_is_repeated,
            bulk_pause_of_a_parent_and_its_child_holds_each_by_itself,
            bulk_pause_lets_a_running_turn_finish,
            bulk_pause_of_many_at_once_counts_each_actor_once,
            bulk_delete_takes_a_parent_and_its_child_in_one_page,
            bulk_delete_by_addresses_or_labels_leaves_the_others,
            // replace_state.rs
            replace_state_writes_the_state_and_the_next_version_and_keeps_everything_else,
            replace_state_refuses_an_absent_instance_a_running_turn_and_another_version,
            replace_state_a_turn_whose_lease_ran_out_cannot_commit_over_it_and_its_claim_is_lost,
            replace_state_refused_for_its_version_leaves_a_lease_that_ran_out,
            replace_state_of_many_at_once_with_one_version_writes_once,
            // label_filter.rs
            label_filter_lists_matching_instances_across_types,
            label_filter_every_label_must_match,
            label_filter_pages_keep_their_order_cursors_and_limit,
            label_filter_matches_values_with_equals_and_names_with_dots,
            label_filter_without_labels_lists_as_before,
            // labels.rs
            labels_a_create_records_its_labels_and_a_repeat_keeps_the_first_ones,
            labels_commit_creates_carry_their_labels_and_disagreeing_ones_are_invalid,
            labels_a_child_inherits_and_overrides_and_an_independent_actor_inherits_nothing,
            labels_more_than_16_after_the_merge_reject_the_commit_whether_the_child_exists_or_not,
            labels_a_new_life_has_the_labels_of_its_new_create,
            // last_turn.rs
            last_turn_a_new_actor_has_none_and_a_done_commit_sets_it_to_the_time_of_its_outcome,
            last_turn_a_reschedule_a_failure_a_cancelled_turn_and_a_turn_that_pauses_itself_set_it,
            last_turn_work_that_is_no_committed_turn_of_the_actor_leaves_it,
            last_turn_a_new_life_of_an_address_starts_with_none,
            // placement.rs
            placement_a_create_records_its_pin_and_a_repeat_keeps_the_first_one,
            placement_foreign_pins_never_take_the_place_of_an_eligible_actor,
            placement_pause_and_expired_leases_apply_to_the_owner_as_to_anyone,
            placement_commit_creates_carry_their_pins_and_disagreeing_pins_are_invalid,
            placement_a_new_life_may_choose_another_pin,
            // type_versions.rs
            type_versions_a_higher_version_replaces_the_registration,
            type_versions_a_lower_or_equal_version_conflicts_and_names_the_rule,
            type_versions_concurrent_replaces_end_at_the_highest_version,
            type_versions_a_claim_with_an_old_hash_admits_nothing_of_a_replaced_type,
            type_versions_registering_over_replaces_any_other_contract,
            // projections.rs
            projections_a_current_result_replaces,
            projections_an_older_result_another_life_or_a_gone_actor_writes_nothing,
            projections_a_busy_actor_gets_rows_of_an_older_snapshot,
            projections_rows_that_stay_the_same_write_only_the_version,
            projections_two_writers_of_one_snapshot_leave_one_set,
            projections_a_superseded_version_writes_nothing,
            projections_the_lag_names_new_and_changed_actors,
            projections_the_types_with_a_handled_actor,
            projections_deleted_and_created_in_one_commit,
            projections_a_late_result_of_another_life_at_the_same_time_writes_nothing,
            projections_a_late_result_of_another_life_after_a_step_back_writes_nothing,
            projections_a_late_result_of_an_actor_restarted_in_one_commit_writes_nothing,
            projections_the_lag_names_another_life_at_the_same_time,
            projections_every_create_starts_a_life_of_its_own,
            projections_a_life_goes_on_over_claims_repeated_creates_and_a_reopen,
            projections_a_deleted_and_recreated_actor_starts_without_rows,
            projections_a_write_against_a_delete_leaves_no_row,
            projections_a_write_against_a_completion_leaves_no_lower_row,
            projections_completing_a_rebuild_removes_the_older_version,
            projections_a_lower_completion_is_superseded_and_an_empty_one_completes,
            projections_rows_are_read_by_filters_in_order_and_pages,
            projections_rows_are_read_and_counted_by_each_condition,
            projections_a_count_has_no_empty_group_and_at_most_1000,
            projections_a_removed_version_reads_as_superseded,
            projections_rows_beyond_the_bounds_are_invalid,
            projections_a_removal_takes_every_version,
            projections_a_scan_across_the_removal_completes_with_rows_missing,
            projections_a_removal_against_a_completion_leaves_no_removed_row,
            projections_a_write_against_a_removal_records_only_its_rows,
            projections_the_stored_ones_are_listed_with_their_versions,
            // stats.rs
            stats_count_per_type_also_for_one_that_is_no_longer_registered,
            paused_filter_lists_the_paused_actors_or_the_others,
            // changes.rs
            changes_creates_pauses_resumes_and_deletes_from_outside_are_reported_after_they_commit,
            changes_a_bulk_pause_reports_the_actors_it_changed_or_one_resync,
            changes_a_replaced_state_is_reported_after_it_commits_and_a_refused_one_is_not,
            changes_a_turn_reports_its_new_state_even_an_equal_one_its_creates_controls_and_restarts_once_each,
            changes_a_stop_and_a_delete_by_a_commit_report_every_removed_actor_with_its_descendants,
            changes_mailbox_lease_watch_registry_node_and_sweep_work_and_a_turn_that_keeps_its_state_report_nothing,
            changes_refused_rolled_back_and_fenced_commits_and_a_failed_turn_report_nothing,
            changes_a_transaction_of_more_than_100_actors_is_one_resync,
        );
    };
}

/// One `#[test]` per case named in `$case`, each running the case against a fresh fixture of `$factory`.
macro_rules! conformance_tests {
    ($factory:expr ; $($case:ident),* $(,)?) => {
        $(
            #[test]
            fn $case() {
                $crate::tests::conformance::runtime().block_on(async {
                    let backend = $factory;
                    if let Some(reason) = $crate::tests::conformance::FixtureFactory::skip_reason(&backend) {
                        eprintln!("skipped: {reason}");
                        return;
                    }
                    $crate::tests::conformance::cases::$case(&backend).await;
                });
            }
        )*
    };
}

macro_rules! case_names {
    ( ; $($case:ident),* $(,)?) => {
        /// The names of every case, in suite order.
        pub const CASES: &[&str] = &[$(stringify!($case)),*];
    };
}

for_each_case!(case_names!());

/// Generates one `#[test]` per conformance case, each running the case against a fresh fixture of `$factory` (an
/// expression of a type implementing [`FixtureFactory`], evaluated once per test).
macro_rules! store_conformance_tests {
    ($factory:expr $(,)?) => {
        for_each_case!(conformance_tests!($factory));
    };
}

// The backends. They come after the macros, which they use.
mod in_memory;
mod in_memory_real_time;
mod postgres;
mod sqlite;

/// Every `pub async fn` of the case modules is listed in [`CASES`], and only those.
#[test]
fn every_case_is_generated() {
    use std::collections::BTreeSet;

    let sources = [
        include_str!("bulk_actors.rs"),
        include_str!("chain.rs"),
        include_str!("changes.rs"),
        include_str!("children.rs"),
        include_str!("control.rs"),
        include_str!("create_on_send.rs"),
        include_str!("filters.rs"),
        include_str!("label_filter.rs"),
        include_str!("labels.rs"),
        include_str!("last_turn.rs"),
        include_str!("lost_claims.rs"),
        include_str!("next_turns.rs"),
        include_str!("s1_to_s10.rs"),
        include_str!("operator.rs"),
        include_str!("placement.rs"),
        include_str!("projections.rs"),
        include_str!("replace_state.rs"),
        include_str!("reschedule.rs"),
        include_str!("retention.rs"),
        include_str!("retry.rs"),
        include_str!("robustness.rs"),
        include_str!("stats.rs"),
        include_str!("turn_cancel.rs"),
        include_str!("type_versions.rs"),
        include_str!("watch_existing.rs"),
        include_str!("watches.rs"),
    ];
    let defined: BTreeSet<&str> = sources
        .iter()
        .flat_map(|s| s.lines())
        .filter_map(|l| l.strip_prefix("pub async fn "))
        .map(|l| l.split(['<', '(']).next().unwrap_or_default())
        .collect();
    let listed: BTreeSet<&str> = CASES.iter().copied().collect();
    assert_eq!(defined, listed);
    assert_eq!(listed.len(), CASES.len(), "a case is listed twice");
}
