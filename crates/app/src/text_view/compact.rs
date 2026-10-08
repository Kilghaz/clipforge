//! Text lanes stay compact: a text command that leaves an empty lane is
//! followed, in the same undo step, by the lane changes that close it.

use clipforge_core::{Command, Project, compact_lanes};

/// `command` followed, in the same undo step, by the lane changes that close
/// the empty lanes it leaves. Returns `command` unchanged when it touches no
/// texts, when it would fail, or when the lanes are already compact.
#[must_use]
pub(crate) fn compact_after(project: &Project, command: Command) -> Command {
    if !touches_texts(&command) {
        return command;
    }
    let mut copy = project.clone();
    if command.clone().apply(&mut copy).is_err() {
        return command;
    }
    let entries = compact_lanes(&copy.texts);
    if entries.is_empty() {
        return command;
    }
    Command::Batch {
        commands: vec![command, Command::SetTexts { entries }],
    }
}

fn touches_texts(command: &Command) -> bool {
    match command {
        Command::InsertTexts { .. } | Command::RemoveTexts { .. } | Command::SetTexts { .. } => {
            true
        }
        Command::Batch { commands } => commands.iter().any(touches_texts),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_view::{LaneDrag, LaneGesture, changes_by_id};
    use clipforge_core::Ticks;
    use clipforge_core::text::TextItem;

    fn text(name: &str, start: u32, lane: u8) -> TextItem {
        let mut t = TextItem::new(
            name,
            Ticks::from_seconds(start.into()),
            Ticks::from_seconds(2),
        );
        t.lane = lane;
        t
    }

    fn project(texts: Vec<TextItem>) -> Project {
        let mut p = Project::new();
        p.texts = texts;
        p
    }

    fn lanes(p: &Project) -> Vec<(String, u8)> {
        p.texts.iter().map(|t| (t.text.clone(), t.lane)).collect()
    }

    fn row(s: &str, l: u8) -> (String, u8) {
        (s.to_owned(), l)
    }

    #[test]
    fn removing_the_only_text_of_a_middle_lane_closes_the_gap() {
        let mut p = project(vec![text("a", 0, 0), text("b", 0, 1), text("c", 0, 2)]);
        let before = p.clone();
        let cmd = compact_after(&p, Command::RemoveTexts { indices: vec![1] });
        assert!(matches!(cmd, Command::Batch { .. }));
        let inverse = cmd.apply(&mut p).unwrap();
        assert_eq!(lanes(&p), vec![row("a", 0), row("c", 1)]);
        inverse.apply(&mut p).unwrap();
        assert_eq!(p.texts, before.texts);
    }

    #[test]
    fn a_lane_move_that_empties_a_lane_is_compacted() {
        let mut p = project(vec![text("a", 0, 0), text("b", 5, 1)]);
        let mut moved = p.texts[0].clone();
        moved.lane = 2;
        let cmd = compact_after(
            &p,
            Command::SetTexts {
                entries: vec![(0, moved)],
            },
        );
        cmd.apply(&mut p).unwrap();
        assert_eq!(lanes(&p), vec![row("a", 1), row("b", 0)]);
    }

    #[test]
    fn an_insert_or_paste_without_gaps_stays_as_it_is() {
        let p = project(vec![text("a", 0, 0)]);
        let cmd = Command::InsertTexts {
            entries: vec![(1, text("b", 5, 0))],
        };
        assert_eq!(compact_after(&p, cmd.clone()), cmd);
    }

    #[test]
    fn clip_commands_are_untouched() {
        let p = project(vec![text("a", 0, 1)]);
        let cmd = Command::RemoveClips { indices: vec![0] };
        assert_eq!(compact_after(&p, cmd.clone()), cmd);
    }

    #[test]
    fn a_failing_command_is_returned_unchanged() {
        let p = project(vec![text("a", 0, 1)]);
        let cmd = Command::RemoveTexts { indices: vec![7] };
        assert_eq!(compact_after(&p, cmd.clone()), cmd);
    }

    fn release(p: &mut Project, drag: &LaneDrag) {
        let entries = changes_by_id(&p.texts, &drag.originals, &drag.current);
        let cmd = compact_after(p, Command::SetTexts { entries });
        cmd.apply(p).unwrap();
    }

    #[test]
    fn a_single_text_dragged_down_and_released_leaves_no_empty_lane() {
        let mut p = project(vec![text("x", 0, 0), text("y", 5, 0)]);
        let id = p.texts[0].id;
        let mut drag = LaneDrag::new(&p.texts, &[id], LaneGesture::Move, 0.0, 0);
        drag.step(&p.texts, Ticks::ZERO, 1);
        release(&mut p, &drag);
        let max = p.texts.iter().map(|t| t.lane).max().unwrap();
        for l in 0..=max {
            assert!(p.texts.iter().any(|t| t.lane == l), "lane {l} is empty");
        }
    }

    #[test]
    fn dragging_the_text_of_lane_zero_past_the_others_shifts_them_up() {
        let mut p = project(vec![text("x", 0, 0), text("y", 0, 1)]);
        let id = p.texts[0].id;
        let mut drag = LaneDrag::new(&p.texts, &[id], LaneGesture::Move, 0.0, 0);
        drag.step(&p.texts, Ticks::ZERO, 2);
        release(&mut p, &drag);
        assert_eq!(lanes(&p), vec![row("x", 1), row("y", 0)]);
    }
}
