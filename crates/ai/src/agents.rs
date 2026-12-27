//! One reader per mode. Each is an `LlmAgent` with the companion's rules and
//! its mode's brief as a fixed instruction (the same every request, so
//! providers can cache it), the writing's context as a per-run instruction, and
//! only the tools its mode needs: the proofreader can fix but not comment, the
//! clarity reader can comment but not fix. Claude Code gets the same
//! instruction and tools ([`crate::claude`]) and runs its own turns.

use crate::context::WritingContext;
use crate::mode::Mode;
use crate::tools::{self, ToolEnv};
use adk_rust::prelude::*;

const MAX_ANSWER_TOKENS: i32 = 8_000;
pub const MAX_TURNS: u32 = 12;

const COMPANION: &str = include_str!("../prompts/companion.md");

fn brief(mode: Mode) -> &'static str {
    match mode {
        Mode::Proofread => include_str!("../prompts/proofread.md"),
        Mode::Clarity => include_str!("../prompts/clarity.md"),
        Mode::Story => include_str!("../prompts/story.md"),
        Mode::Poem => include_str!("../prompts/poem.md"),
        Mode::Essay => include_str!("../prompts/essay.md"),
        Mode::Notes => include_str!("../prompts/notes.md"),
        Mode::Chat => include_str!("../prompts/chat.md"),
    }
}

pub fn author(mode: Mode) -> String {
    format!("memoire_{}", mode.key())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toolbox {
    pub note: bool,
    pub ask: bool,
    pub fix: bool,
    pub recall: bool,
    pub continuity: bool,
}

pub fn toolbox(mode: Mode) -> Toolbox {
    let t = |note, ask, fix, recall, continuity| Toolbox {
        note,
        ask,
        fix,
        recall,
        continuity,
    };
    match mode {
        Mode::Proofread => t(false, false, true, false, false),
        Mode::Clarity => t(true, true, false, false, false),
        Mode::Story => t(true, true, false, true, true),
        Mode::Poem => t(true, true, false, false, false),
        Mode::Essay => t(true, true, true, false, false),
        Mode::Notes => t(true, true, false, true, false),
        Mode::Chat => t(true, true, false, true, false),
    }
}

fn temperature(mode: Mode) -> f32 {
    match mode {
        Mode::Proofread => 0.0,
        Mode::Clarity | Mode::Essay | Mode::Notes => 0.3,
        Mode::Story | Mode::Poem | Mode::Chat => 0.5,
    }
}

pub fn instruction(mode: Mode) -> String {
    format!("{COMPANION}\n\n{}", brief(mode))
}

pub fn tools(mode: Mode, env: ToolEnv) -> Vec<Arc<dyn Tool>> {
    let allowed = toolbox(mode);
    let mut out = Vec::new();
    if allowed.note {
        out.push(tools::add_note(env.clone()));
    }
    if allowed.ask {
        out.push(tools::ask(env.clone()));
    }
    if allowed.fix {
        out.push(tools::propose_fix(env.clone()));
    }
    if allowed.continuity {
        out.push(tools::check_continuity(env.clone()));
    }
    if allowed.recall
        && let Some(index) = env.index.clone()
    {
        out.push(tools::recall(env, index));
    }
    out
}

pub fn build(mode: Mode, model: Arc<dyn Llm>, env: ToolEnv) -> Result<Arc<dyn Agent>> {
    let context: Arc<WritingContext> = env.context.clone();
    let mut builder = LlmAgentBuilder::new(author(mode))
        .description(format!("Memoire's {} reader", mode.label().to_lowercase()))
        .model(model)
        .static_instruction(instruction(mode))
        .instruction_provider(Box::new(move |_ctx| {
            let text = context.render(mode);
            Box::pin(async move { Ok(text) })
        }))
        .temperature(temperature(mode))
        .max_iterations(MAX_TURNS)
        .max_output_tokens(MAX_ANSWER_TOKENS);
    for tool in tools(mode, env) {
        builder = builder.tool(tool);
    }
    Ok(Arc::new(builder.build()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofreader_only_fixes() {
        let t = toolbox(Mode::Proofread);
        assert!(t.fix && !t.note && !t.ask && !t.recall);
    }

    #[test]
    fn only_proofread_and_essay_may_fix() {
        for mode in Mode::ALL {
            assert_eq!(
                toolbox(mode).fix,
                matches!(mode, Mode::Proofread | Mode::Essay),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn only_the_story_reader_checks_continuity() {
        for mode in Mode::ALL {
            assert_eq!(toolbox(mode).continuity, mode == Mode::Story, "{mode:?}");
        }
    }

    #[test]
    fn every_brief_is_written() {
        for mode in Mode::ALL {
            assert!(brief(mode).starts_with("Mode:"), "{mode:?}");
        }
        assert!(COMPANION.contains("Never write the writer's prose"));
    }
}
