//! Tests of slots joined by a `phi`.

use super::super::tests::{HEAD, run, slots};

/// Two arms filling their own slot, a tail picking one by `phi`, as -O2
/// leaves them; `after` follows the tail's read.
fn joined(after: &str) -> String {
    format!(
        "{HEAD}define void @f(i1 %c) {{
entry:
  %a = alloca %Big
  %b = alloca %Big
  br i1 %c, label %one, label %two
one:
  call void @use(ptr %a)
  br label %tail
two:
  call void @use(ptr %b)
  br label %tail
tail:
  %p = phi ptr [ %a, %one ], [ %b, %two ]
  call void @use(ptr %p)
{after}  ret void
}}"
    )
}

#[test]
fn slots_meeting_only_in_a_phi_become_one() {
    let out = run(&joined(""));
    assert_eq!(slots(&out, "%Big"), 1, "{out}");
    assert!(!out.contains(" = phi "), "{out}");
}

#[test]
fn a_slot_used_again_after_the_phi_keeps_the_group_apart() {
    // `a` is read after the tail: merged, `b`'s value could replace it.
    let out = run(&joined("  call void @use(ptr %a)\n"));
    assert_eq!(slots(&out, "%Big"), 2, "{out}");
}

#[test]
fn a_slot_written_on_the_way_to_another_ones_pick_keeps_them_apart() {
    // `b` is written in `two`, on the path along which the `phi` later
    // picks `a` (from `three`): merged, `a`'s value would be lost.
    let ir = format!(
        "{HEAD}define void @f(i1 %c) {{
entry:
  %a = alloca %Big
  %b = alloca %Big
  call void @use(ptr %a)
  br i1 %c, label %two, label %four
two:
  call void @use(ptr %b)
  br label %three
three:
  br label %tail
four:
  call void @use(ptr %b)
  br label %tail
tail:
  %p = phi ptr [ %a, %three ], [ %b, %four ]
  call void @use(ptr %p)
  ret void
}}"
    );
    let out = run(&ir);
    assert_eq!(slots(&out, "%Big"), 2, "{out}");
}

#[test]
fn a_phi_of_other_pointers_or_types_is_left_alone() {
    let ir = format!(
        "{HEAD}define void @f(i1 %c, ptr %q) {{
entry:
  %a = alloca %Big
  %b = alloca %Other
  br i1 %c, label %one, label %two
one:
  call void @use(ptr %a)
  br label %tail
two:
  call void @use(ptr %b)
  br label %tail
tail:
  %p = phi ptr [ %a, %one ], [ %q, %two ]
  %r = phi ptr [ %a, %one ], [ %b, %two ]
  call void @use(ptr %p)
  call void @use(ptr %r)
  ret void
}}"
    );
    let out = run(&ir);
    assert_eq!((slots(&out, "%Big"), slots(&out, "%Other")), (1, 1));
    assert_eq!(out.matches(" = phi ").count(), 2, "{out}");
}

#[test]
fn a_slot_used_before_another_in_the_block_a_phi_takes_it_from_merges() {
    // In `one`, `b` is done with before `a` is filled for the tail.
    let ir = format!(
        "{HEAD}define void @f(i1 %c) {{
entry:
  %a = alloca %Big
  %b = alloca %Big
  br i1 %c, label %one, label %two
one:
  call void @use(ptr %b)
  call void @use(ptr %a)
  br label %tail
two:
  call void @use(ptr %b)
  br label %tail
tail:
  %p = phi ptr [ %a, %one ], [ %b, %two ]
  call void @use(ptr %p)
  ret void
}}"
    );
    let out = run(&ir);
    assert_eq!(slots(&out, "%Big"), 1, "{out}");
    assert!(!out.contains(" = phi "), "{out}");
}

#[test]
fn phis_picking_fields_of_two_slots_are_lifted_and_the_slots_merged() {
    // SROA's shape: one `phi` per field instead of one `phi` of the slots.
    let ir = format!(
        "{HEAD}define i64 @f(i1 %c) {{
entry:
  %a = alloca %Big
  %b = alloca %Big
  br i1 %c, label %one, label %two
one:
  %a8 = getelementptr inbounds i8, ptr %a, i64 8
  %a16 = getelementptr inbounds i8, ptr %a, i64 16
  call void @use(ptr %a)
  br label %tail
two:
  %b8 = getelementptr inbounds i8, ptr %b, i64 8
  %b16 = getelementptr inbounds i8, ptr %b, i64 16
  call void @use(ptr %b)
  br label %tail
tail:
  %p8 = phi ptr [ %a8, %one ], [ %b8, %two ]
  %p16 = phi ptr [ %a16, %one ], [ %b16, %two ]
  %v = load i64, ptr %p8
  %w = load i64, ptr %p16
  %s = add i64 %v, %w
  ret i64 %s
}}"
    );
    let out = run(&ir);
    assert_eq!(slots(&out, "%Big"), 1, "{out}");
    assert!(!out.contains(" = phi "), "{out}");
}

#[test]
fn two_phis_picking_the_same_slots_merge_them_together() {
    // Each `phi` alone would see the other as a place the slots escape to.
    let ir = format!(
        "{HEAD}define void @f(i1 %c) {{
entry:
  %a = alloca %Big
  %b = alloca %Big
  br i1 %c, label %one, label %two
one:
  call void @use(ptr %a)
  br label %tail
two:
  call void @use(ptr %b)
  br label %tail
tail:
  %p = phi ptr [ %a, %one ], [ %b, %two ]
  %q = phi ptr [ %a, %one ], [ %b, %two ]
  call void @use(ptr %p)
  call void @use(ptr %q)
  ret void
}}"
    );
    let out = run(&ir);
    assert_eq!(slots(&out, "%Big"), 1, "{out}");
    assert!(!out.contains(" = phi "), "{out}");
}
