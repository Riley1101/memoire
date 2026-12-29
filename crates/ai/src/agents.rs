//! One reader per mode, all in one table ([`reader`]): its brief, its tools and
//! its temperature. Each is an `LlmAgent` with the companion's rules, how to use
//! the tools it has and its mode's brief as a fixed instruction (the same every
//! request, so providers can cache it), the writing's context as a per-run
//! instruction, and only the tools its mode needs: the proofreader can fix but
//! not comment, the clarity reader can comment but not fix. Claude Code and
//! OpenAI Codex get the same instruction and tools ([`crate::local`]) and run
//! their own turns.
//!
//! `recall` is left out, of the tools and the instruction, when there is no
//! library to search. To add a tool, add a [`ToolKind`] and list it here for the
//! modes that need it.

use crate::context::WritingContext;
use crate::mode::Mode;
use crate::tools::{ToolEnv, ToolKind};
use adk_rust::prelude::*;

const MAX_ANSWER_TOKENS: i32 = 8_000;
pub const MAX_TURNS: u32 = 12;

const COMPANION: &str = include_str!("../prompts/companion.md");
const TOOLS_GO_HERE: &str = "{tools}";

pub struct Reader {
    pub brief: &'static str,
    pub tools: &'static [ToolKind],
    pub temperature: f32,
}

pub fn reader(mode: Mode) -> Reader {
    use ToolKind::{
        AddNote, Ask, CheckContinuity, FindEchoes, ListNotes, ProposeFix, ReadSheet, Recall,
    };
    match mode {
        Mode::Proofread => Reader {
            brief: include_str!("../prompts/proofread.md"),
            tools: &[ProposeFix],
            temperature: 0.0,
        },
        Mode::Clarity => Reader {
            brief: include_str!("../prompts/clarity.md"),
            tools: &[AddNote, Ask, FindEchoes],
            temperature: 0.3,
        },
        Mode::Story => Reader {
            brief: include_str!("../prompts/story.md"),
            tools: &[AddNote, Ask, CheckContinuity, ReadSheet, Recall],
            temperature: 0.5,
        },
        Mode::Poem => Reader {
            brief: include_str!("../prompts/poem.md"),
            tools: &[AddNote, Ask],
            temperature: 0.5,
        },
        Mode::Essay => Reader {
            brief: include_str!("../prompts/essay.md"),
            tools: &[AddNote, Ask, ProposeFix, FindEchoes],
            temperature: 0.3,
        },
        Mode::Chat => Reader {
            brief: include_str!("../prompts/chat.md"),
            tools: &[AddNote, Ask, FindEchoes, ReadSheet, Recall, ListNotes],
            temperature: 0.5,
        },
    }
}

pub fn author(mode: Mode) -> String {
    format!("memoire_{}", mode.key())
}

fn usable(mode: Mode, env: &ToolEnv) -> impl Iterator<Item = ToolKind> {
    let searchable = env.index.is_some();
    let tools = reader(mode).tools.iter().copied();
    tools.filter(move |kind| searchable || *kind != ToolKind::Recall)
}

pub fn instruction(mode: Mode, env: &ToolEnv) -> String {
    let guidance: Vec<&str> = usable(mode, env).map(ToolKind::guidance).collect();
    let companion = COMPANION.replace(TOOLS_GO_HERE, &guidance.join("\n"));
    format!("{companion}\n\n{}", reader(mode).brief)
}

pub fn tools(mode: Mode, env: &ToolEnv) -> Vec<Arc<dyn Tool>> {
    usable(mode, env)
        .filter_map(|kind| kind.build(env.clone()))
        .collect()
}

pub fn build(mode: Mode, model: Arc<dyn Llm>, env: ToolEnv) -> Result<Arc<dyn Agent>> {
    let context: Arc<WritingContext> = env.context.clone();
    let mut builder = LlmAgentBuilder::new(author(mode))
        .description(format!("Memoire's {} reader", mode.label().to_lowercase()))
        .model(model)
        .static_instruction(instruction(mode, &env))
        .instruction_provider(Box::new(move |_ctx| {
            let text = context.render(mode);
            Box::pin(async move { Ok(text) })
        }))
        .temperature(reader(mode).temperature)
        .max_iterations(MAX_TURNS)
        .max_output_tokens(MAX_ANSWER_TOKENS);
    for tool in tools(mode, &env) {
        builder = builder.tool(tool);
    }
    Ok(Arc::new(builder.build()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;
    use crate::provider::Settings;
    use crate::usage::{Job, Meter};

    fn env(mode: Mode, index: Option<Arc<Index>>) -> ToolEnv {
        ToolEnv {
            events: futures_channel::mpsc::unbounded().0,
            context: Arc::default(),
            index,
            settings: Settings::open_router("test", "scripted"),
            meter: Meter::new(Job::Read(mode), None),
            steps: Arc::default(),
        }
    }

    fn library() -> Option<Arc<Index>> {
        Some(Arc::new(Index::in_memory().unwrap()))
    }

    #[test]
    fn proofreader_only_fixes() {
        assert_eq!(reader(Mode::Proofread).tools, [ToolKind::ProposeFix]);
    }

    #[test]
    fn only_proofread_and_essay_may_fix() {
        for mode in Mode::ALL {
            assert_eq!(
                reader(mode).tools.contains(&ToolKind::ProposeFix),
                matches!(mode, Mode::Proofread | Mode::Essay),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn only_the_story_reader_checks_continuity() {
        for mode in Mode::ALL {
            assert_eq!(
                reader(mode).tools.contains(&ToolKind::CheckContinuity),
                mode == Mode::Story,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn a_reader_is_told_of_the_tools_it_has_and_no_others() {
        for mode in Mode::ALL {
            let env = env(mode, library());
            let told = instruction(mode, &env);
            assert!(!told.contains(TOOLS_GO_HERE));
            let has = tools(mode, &env);
            assert_eq!(has.len(), reader(mode).tools.len());
            for kind in ToolKind::ALL {
                let tool = kind.build(env.clone()).unwrap();
                assert!(kind.guidance().contains(&format!("`{}`", tool.name())));
                assert_eq!(
                    told.contains(&format!("`{}`", tool.name())),
                    has.iter().any(|t| t.name() == tool.name()),
                    "{mode:?} {}",
                    tool.name()
                );
            }
        }
    }

    #[test]
    fn without_a_library_there_is_no_recall() {
        let env = env(Mode::Chat, None);
        assert!(!tools(Mode::Chat, &env).iter().any(|t| t.name() == "recall"));
        assert!(!instruction(Mode::Chat, &env).contains("`recall`"));
    }

    #[test]
    fn every_brief_is_written() {
        for mode in Mode::ALL {
            assert!(reader(mode).brief.starts_with("Mode:"), "{mode:?}");
        }
        assert!(COMPANION.contains("Never write the writer's prose"));
    }
}
