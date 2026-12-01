//! Structured acceptance brief for delegated sub-agents.

use std::fmt::Write as _;

/// Structured expectations attached to a sub-agent's job before it begins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AcceptanceBrief {
    pub role: String,
    pub job: String,
    pub criteria: Vec<String>,
    pub skill_names: Vec<String>,
}

impl AcceptanceBrief {
    #[must_use]
    pub fn format_prompt(&self) -> String {
        let mut out =
            String::from("Supervision brief (how your work is reviewed when you finish):");
        if !self.role.trim().is_empty() {
            let _ = write!(out, "\n- Role: {}", self.role.trim());
        }
        if !self.skill_names.is_empty() {
            let _ = write!(out, "\n- Active skills: {}", self.skill_names.join(", "));
        }
        for criterion in &self.criteria {
            let trimmed = criterion.trim();
            if !trimmed.is_empty() {
                let _ = write!(out, "\n- {trimmed}");
            }
        }
        out
    }
}

/// Build an [`AcceptanceBrief`] for a sub-agent from its job, role, and matching skills.
#[must_use]
pub fn acceptance_brief(job: &str, role: &str, skill_names: &[String]) -> AcceptanceBrief {
    let mut criteria = vec![
        "Verify every claim directly against tool output; never assume or fabricate results."
            .to_owned(),
        "Keep changes scoped strictly to the assigned job and leave a concise summary of what changed and what remains open."
            .to_owned(),
    ];
    let lower = job.to_ascii_lowercase();
    if lower.contains("test") || lower.contains("fix") || lower.contains("bug") {
        criteria.push(
            "Run the relevant checks or tests after making changes and report their exact outcome."
                .to_owned(),
        );
    }
    if lower.contains("draft") || lower.contains("email") || lower.contains("reply") {
        criteria.push(
            "Prepare drafts only; never send messages outside the workspace without explicit approval."
                .to_owned(),
        );
    }
    AcceptanceBrief {
        role: role.trim().to_owned(),
        job: job.trim().to_owned(),
        criteria,
        skill_names: skill_names.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_brief_tailors_criteria_to_job_and_skills() {
        let b = acceptance_brief(
            "Fix the login bug and run unit tests",
            "Engineer",
            &["Rust Style".into()],
        );
        let text = b.format_prompt();
        assert!(text.contains("Role: Engineer"));
        assert!(text.contains("Active skills: Rust Style"));
        assert!(text.contains("Run the relevant checks"));
    }
}
