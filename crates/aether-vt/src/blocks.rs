use aether_core::BlockMark;
use aether_grid::Position;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// One prompt, its command and its output, from OSC 133 marks.
///
/// Any program can print these marks, so blocks are a navigation aid only:
/// nothing may treat the exit code or command text as verified.
#[derive(Clone, Debug)]
pub struct Block {
    pub prompt: Position,
    pub command: Option<Position>,
    /// The command line, saved when it started to run.
    pub text: String,
    pub output: Option<Position>,
    pub end: Option<Position>,
    pub exit: Option<i32>,
    pub started: Option<Instant>,
    pub duration: Option<Duration>,
    /// The prompt line was cleared from the screen while the command ran.
    pub erased: bool,
}

impl Block {
    pub fn new(prompt: Position) -> Self {
        Self {
            prompt,
            command: None,
            text: String::new(),
            output: None,
            end: None,
            exit: None,
            started: None,
            duration: None,
            erased: false,
        }
    }

    pub fn mark(&self) -> BlockMark {
        if self.erased {
            return BlockMark::None;
        }
        match (self.output, self.end, self.exit) {
            (None, ..) => BlockMark::None,
            (_, None, _) => BlockMark::Running,
            (_, _, Some(0) | None) => BlockMark::Success,
            _ => BlockMark::Failure,
        }
    }

    pub fn positions(&mut self) -> impl Iterator<Item = &mut Position> {
        std::iter::once(&mut self.prompt)
            .chain(&mut self.command)
            .chain(&mut self.output)
            .chain(&mut self.end)
    }
}

#[derive(Debug, Default)]
pub struct Blocks {
    pub list: VecDeque<Block>,
}

impl Blocks {
    pub fn push(&mut self, block: Block, max: usize) {
        // A prompt redrawn in place replaces the unused one before it.
        if self.list.back().is_some_and(|b| b.output.is_none()) {
            self.list.pop_back();
        }
        self.list.push_back(block);
        while self.list.len() > max {
            self.list.pop_front();
        }
    }

    pub fn evict_before(&mut self, row: u64) {
        while self.list.front().is_some_and(|b| b.prompt.row < row) {
            self.list.pop_front();
        }
    }

    /// Forgets blocks whose prompt is in the erased rows `from..to`. The one
    /// still running stays, with its output starting over at `cursor`.
    pub fn erase(&mut self, from: u64, to: u64, cursor: Position) {
        let last = self.list.len().saturating_sub(1);
        let mut i = 0;
        self.list.retain_mut(|b| {
            let running = i == last && b.output.is_some() && b.end.is_none();
            i += 1;
            if !(from..to).contains(&b.prompt.row) {
                return true;
            }
            if running {
                b.erased = true;
                b.prompt = Position { row: from, col: 0 };
                b.command = None;
                b.output = Some(cursor);
            }
            running
        });
    }

    pub fn mark_at(&self, row: u64) -> BlockMark {
        let first = self.list.partition_point(|b| b.prompt.row < row);
        let here = self.list.range(first..).take_while(|b| b.prompt.row == row);
        here.map(Block::mark).find(|m| *m != BlockMark::None).unwrap_or_default()
    }
}
