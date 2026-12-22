use crate::{
    analysis::{quote_shell_arg, CommitPlan},
    path_classification::{self, ChangeConcept},
};

/// Describe one existing group without changing its membership or priority.
pub trait CommitMessageGenerator {
    fn generate(&self, plan: &CommitPlan) -> String;
}

pub struct Heuristic;

impl CommitMessageGenerator for Heuristic {
    fn generate(&self, plan: &CommitPlan) -> String {
        let paths = &plan.files;
        match plan.concept {
            ChangeConcept::Analysis => {
                "refactor(analysis): centralize status and path classification"
            }
            ChangeConcept::AgentsDocs => "docs(agents): update agent documentation",
            ChangeConcept::Skill
                if path_classification::docs_only(paths)
                    && !path_classification::is_agent_skill_enhancement(paths) =>
            {
                "docs(skill): update skill documentation"
            }
            ChangeConcept::Skill => "feat(skill): expand skill examples and evals",
            ChangeConcept::CommitEngine => "feat(commit): sharpen path-based scope inference",
            ChangeConcept::Output => "feat(output): improve terminal rendering",
            ChangeConcept::Pr => "feat(pr): update PR draft helper",
            ChangeConcept::Hooks => "feat(hooks): update hook installation",
            ChangeConcept::Github => "feat(github): update GitHub workflow infrastructure",
            ChangeConcept::RunChecks => "feat(run): update configured check execution",
            ChangeConcept::Init => "feat(init): update workflow initialization",
            ChangeConcept::Changes => "feat(changes): review working tree changes",
            ChangeConcept::Scoop => "chore(scoop): update Scoop packaging",
            ChangeConcept::GithubCi => "ci(github): update GitHub Actions workflow",
            ChangeConcept::GithubTemplate => "docs(github): update pull request template",
            ChangeConcept::Rust if path_classification::tests_only(paths) => {
                "test(cli): add coverage"
            }
            ChangeConcept::Rust => "feat: update Rust workflow tooling",
            ChangeConcept::Docs if path_classification::includes_product_docs(paths) => {
                "docs(product): update product documentation"
            }
            ChangeConcept::Docs => "docs: update documentation",
            ChangeConcept::Config => "chore(config): update configuration",
            ChangeConcept::Other => "chore: update project files",
        }
        .to_owned()
    }
}

pub fn git_commit_command(message: &str) -> String {
    format!("git commit -m {}", quote_shell_arg(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::Confidence;

    fn generate(concept: ChangeConcept, files: &[&str]) -> String {
        Heuristic.generate(&CommitPlan {
            concept,
            files: files.iter().map(|path| path.to_string()).collect(),
            confidence: Confidence::Medium,
            reasons: vec![],
            warnings: vec![],
        })
    }

    #[test]
    fn rust_tests_only_use_test_type() {
        assert_eq!(
            generate(ChangeConcept::Rust, &["tests/cli.rs"]),
            "test(cli): add coverage"
        );
        assert_eq!(
            generate(ChangeConcept::Rust, &["tests/cli.rs", "src/lib.rs"]),
            "feat: update Rust workflow tooling"
        );
    }

    #[test]
    fn documentation_scope_depends_on_plan_paths() {
        assert_eq!(
            generate(ChangeConcept::Docs, &["README.md"]),
            "docs: update documentation"
        );
        assert_eq!(
            generate(ChangeConcept::Docs, &["README.md", r"docs\product.md"]),
            "docs(product): update product documentation"
        );
        assert_eq!(
            generate(ChangeConcept::Skill, &["skills/koba/SKILL.md"]),
            "docs(skill): update skill documentation"
        );
        assert_eq!(
            generate(
                ChangeConcept::Skill,
                &["skills/koba/SKILL.md", "evals/trigger-evals.json"]
            ),
            "feat(skill): expand skill examples and evals"
        );
    }
}
