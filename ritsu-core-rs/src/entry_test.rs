// Copyright 2026 Naoyuki Kawano
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
// =============================================================================
use crate::entry::{ProcessEntry, ProcessState};

fn init_test_logger() {
    let _ = flexi_logger::Logger::try_with_str("trace")
        .unwrap()
        .log_to_stderr()
        .write_mode(flexi_logger::WriteMode::SupportCapture)
        .start();
}

#[test]
fn test_new() {
    init_test_logger();

    // cycle trigger.
    let entry = ProcessEntry::new(1, &vec![], false);
    assert_eq!(entry.cid, 1);
    assert_eq!(entry.state, ProcessState::Idle);
    assert_eq!(entry.dependency_statuses.len(), 0);
    assert_eq!(entry.is_floating, false);

    // depends trigger.
    let entry = ProcessEntry::new(2, &vec![1, 3], true);
    assert_eq!(entry.cid, 2);
    assert_eq!(entry.state, ProcessState::Idle);
    assert_eq!(entry.dependency_statuses.len(), 2);
    assert_eq!(entry.dependency_statuses.iter().find(|x| x.0 == 0), None);
    assert_eq!(
        entry.dependency_statuses.iter().find(|x| x.0 == 1),
        Some(&(1, false))
    );
    assert_eq!(
        entry.dependency_statuses.iter().find(|x| x.0 == 3),
        Some(&(3, false))
    );
    assert_eq!(entry.is_floating, true);
}

#[test]
fn test_set_state() {
    init_test_logger();

    let mut entry = ProcessEntry::new(1, &vec![], false);
    assert_eq!(entry.state, ProcessState::Idle);

    // normal Idle -> Ready -> Running -> Idle flow.
    entry.state = ProcessState::Idle; // Ensure starting from Idle
    assert!(entry.set_state(ProcessState::Ready));
    assert!(entry.set_state(ProcessState::Running));
    assert!(entry.set_state(ProcessState::Idle));

    // Running -> Overrun -> Late -> Idle flow.
    entry.state = ProcessState::Ready; // Ensure starting from Ready
    assert!(entry.set_state(ProcessState::Running));
    assert!(entry.set_state(ProcessState::Overrun));
    assert!(entry.set_state(ProcessState::Late));
    assert!(entry.set_state(ProcessState::Idle));
    assert!(entry.set_state(ProcessState::Ready));

    // Running -> Overrun -> Idle -> Ready recovery flow (e.g., lost START packet).
    entry.state = ProcessState::Ready;
    assert!(entry.set_state(ProcessState::Running));
    assert!(entry.set_state(ProcessState::Overrun));
    assert!(entry.set_state(ProcessState::Idle));
    assert!(entry.set_state(ProcessState::Ready));

    // Idle -> Late -> Idle flow.
    entry.state = ProcessState::Idle; // Ensure starting from Idle
    assert!(entry.set_state(ProcessState::Late));
    assert!(entry.set_state(ProcessState::Idle));
    assert!(entry.set_state(ProcessState::Ready));

    // Ready -> Skip -> Ready
    entry.state = ProcessState::Ready;
    assert!(entry.set_state(ProcessState::Skip));
    assert!(entry.set_state(ProcessState::Ready));

    // Invalid transitions
    entry.state = ProcessState::Ready;
    assert!(!entry.set_state(ProcessState::Overrun)); // From Ready to Overrun is invalid
    assert!(!entry.set_state(ProcessState::Late)); // From Ready to Late is invalid

    entry.state = ProcessState::Running;
    assert!(!entry.set_state(ProcessState::Ready)); // Running to Ready is invalid
    assert!(!entry.set_state(ProcessState::Late)); // Running to Late is invalid

    entry.state = ProcessState::Overrun;
    assert!(!entry.set_state(ProcessState::Ready)); // Overrun to Ready is invalid
    assert!(!entry.set_state(ProcessState::Running)); // Overrun to Running is invalid
    assert!(!entry.set_state(ProcessState::Skip)); // Overrun to Skip is invalid

    // Self-transitions are disallowed for all states.
    for state in [
        ProcessState::Ready,
        ProcessState::Running,
        ProcessState::Overrun,
        ProcessState::Idle,
        ProcessState::Skip,
        ProcessState::Late,
    ] {
        entry.state = state;
        assert!(!entry.set_state(state));
        assert_eq!(entry.state, state);
    }
}

#[test]
fn test_is_dependent() {
    init_test_logger();

    // cycle trigger.
    let entry = ProcessEntry::new(1, &vec![], false);
    assert_eq!(entry.is_dependent(), false);

    // depends trigger.
    let entry = ProcessEntry::new(2, &vec![1, 3], true);
    assert_eq!(entry.is_dependent(), true);
}

#[test]
fn test_is_dependency_met() {
    init_test_logger();

    // cycle trigger.
    let entry = ProcessEntry::new(1, &vec![], false);
    assert_eq!(entry.is_dependency_met(), true);

    // depends trigger.
    let mut entry = ProcessEntry::new(2, &vec![1, 3], true);
    assert_eq!(entry.is_dependency_met(), false);

    entry.mark_dependency_complete(1);
    assert_eq!(entry.is_dependency_met(), false);

    entry.mark_dependency_complete(3);
    assert_eq!(entry.is_dependency_met(), true);
}

#[test]
fn test_mark_dependency_complete() {
    init_test_logger();

    // cycle trigger.
    let mut entry = ProcessEntry::new(1, &vec![], false);
    entry.mark_dependency_complete(3); // no effect.
    assert_eq!(entry.is_dependency_met(), true);

    // depends trigger.
    let mut entry = ProcessEntry::new(2, &vec![1, 3], true);
    assert_eq!(entry.is_dependency_met(), false);

    entry.mark_dependency_complete(1);
    assert_eq!(entry.is_dependency_met(), false);

    entry.mark_dependency_complete(2);
    assert_eq!(entry.is_dependency_met(), false);

    entry.mark_dependency_complete(3);
    assert_eq!(entry.is_dependency_met(), true);
}

#[test]
fn test_reset_dependency_statuses() {
    init_test_logger();

    // cycle trigger.
    let mut entry = ProcessEntry::new(1, &vec![], false);
    entry.reset_dependency_statuses(); // no effect.
    assert_eq!(entry.is_dependency_met(), true);

    // depends trigger.
    let mut entry = ProcessEntry::new(2, &vec![1, 3], true);
    entry.mark_dependency_complete(1);
    entry.mark_dependency_complete(3);
    assert_eq!(entry.is_dependency_met(), true);

    entry.reset_dependency_statuses();
    assert_eq!(entry.is_dependency_met(), false);
    assert_eq!(entry.dependency_statuses.len(), 2);
}

#[test]
fn test_reset_dependency_statuses_in() {
    init_test_logger();

    // cycle trigger.
    let mut entry = ProcessEntry::new(1, &vec![], false);
    entry.reset_dependency_statuses_in(&[1, 3]); // no effect.
    assert_eq!(entry.is_dependency_met(), true);

    // depends trigger.
    let mut entry = ProcessEntry::new(2, &vec![1, 3, 5], true);
    entry.mark_dependency_complete(1);
    entry.mark_dependency_complete(3);
    entry.mark_dependency_complete(5);
    assert_eq!(entry.is_dependency_met(), true);
    assert_eq!(entry.unmet_dependencies, 0);

    // Only reset dependencies in filter.
    entry.reset_dependency_statuses_in(&[1, 3, 99]);
    assert_eq!(entry.is_dependency_met(), false);
    assert_eq!(entry.unmet_dependencies, 2);

    assert_eq!(
        entry.dependency_statuses.iter().find(|x| x.0 == 1),
        Some(&(1, false))
    );
    assert_eq!(
        entry.dependency_statuses.iter().find(|x| x.0 == 3),
        Some(&(3, false))
    );
    assert_eq!(
        entry.dependency_statuses.iter().find(|x| x.0 == 5),
        Some(&(5, true))
    );
}
