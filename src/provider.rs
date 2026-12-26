use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};

pub struct Provider {
    name: &'static str,
    model: &'static str,
    key: &'static str,
    endpoint: &'static str,
}

const PROVIDERS: &[Provider] = &[
    Provider {
        name: "openai",
        model: "gpt-6-luna",
        key: "OPENAI_API_KEY",
        endpoint: "https://api.openai.com/v1/chat/completions",
    },
    Provider {
        name: "claude",
        model: "claude-haiku-5-5",
        key: "ANTHROPIC_API_KEY",
        endpoint: "https://api.anthropic.com/v1/chat/completions",
    },
    Provider {
        name: "gemini",
        model: "gemini-helium",
        key: "GEMINI_API_KEY",
        endpoint: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
    },
    Provider {
        name: "groq",
        model: "openai/gpt-oss-20b",
        key: "GROQ_API_KEY",
        endpoint: "https://api.groq.com/openai/v1/chat/completions",
    },
];

fn lookup(name: &str) -> Result<&'static Provider, String> {
    PROVIDERS
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| "Unknown provider. Run gitsloth setup to choose one.".into())
}

fn path() -> Result<PathBuf, String> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })
        .map(|p| p.join("gitsloth/provider"))
        .ok_or_else(|| "Set HOME or XDG_CONFIG_HOME to locate GitSloth settings".into())
}

pub fn current() -> Result<&'static Provider, String> {
    match fs::read_to_string(path()?) {
        Ok(name) => lookup(&name),
        Err(e) if e.kind() == io::ErrorKind::NotFound => lookup("openai"),
        Err(e) => Err(format!("Cannot read GitSloth settings: {e}")),
    }
}

pub fn configure(args: &[String]) -> Result<(), String> {
    let choice = match args {
        [cmd] if cmd == "setup" => {
            println!("Choose where to send your staged diff, branch and status:");
            for (i, p) in PROVIDERS.iter().enumerate() {
                println!("{}) {} ({})", i + 1, p.name, p.model);
            }
            print!("Provider number or name: ");
            io::stdout().flush().map_err(|e| e.to_string())?;
            let mut answer = String::new();
            io::stdin()
                .read_line(&mut answer)
                .map_err(|e| e.to_string())?;
            match answer.trim().parse::<usize>() {
                Ok(n) => PROVIDERS
                    .get(n.checked_sub(1).ok_or("Invalid selection")?)
                    .ok_or("Invalid selection")?,
                Err(_) => lookup(&answer)?,
            }
        }
        [cmd, name] if cmd == "provider" => lookup(name)?,
        [cmd] if cmd == "provider" => {
            current()?.show();
            return Ok(());
        }
        _ => return Err("Usage: gitsloth setup | gitsloth provider [name]".into()),
    };
    let file = path()?;
    fs::create_dir_all(file.parent().unwrap())
        .and_then(|_| fs::write(file, choice.name))
        .map_err(|e| format!("Cannot save provider: {e}"))?;
    choice.show();
    Ok(())
}

impl Provider {
    fn show(&self) {
        println!("Provider: {} ({})", self.name, self.model);
        if self.api_key().is_err() {
            println!("Set {} before generating messages.", self.key);
        }
    }

    fn api_key(&self) -> Result<String, String> {
        env::var(self.key)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "{} requires {}. Run gitsloth setup to switch providers.",
                    self.name, self.key
                )
            })
    }

    fn body(&self, prompt: &str) -> Value {
        let mut body = json!({"model":self.model,"messages":[{"role":"user","content":prompt}]});
        if self.name == "openai" {
            body["reasoning_effort"] = json!("low");
        }
        body
    }

    pub fn generate(&self, prompt: &str) -> Result<String, String> {
        let key = self.api_key()?;
        let response = ureq::post(self.endpoint)
            .set("Authorization", &format!("Bearer {key}"))
            .set("Content-Type", "application/json")
            .send_string(&self.body(prompt).to_string())
            .map_err(|e| format!("{} request failed: {e}", self.name))?;
        let content = response.into_string().map_err(|e| e.to_string())?;
        self.parse_response(&content)
    }

    fn parse_response(&self, content: &str) -> Result<String, String> {
        let parsed: Value = serde_json::from_str(content).map_err(|e| e.to_string())?;
        parsed
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{} returned no message content", self.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_openai_sets_reasoning() {
        for p in PROVIDERS {
            let body = p.body("test");
            assert_eq!(body["model"], p.model);
            assert_eq!(body["messages"][0]["content"], "test");
            assert_eq!(
                body.get("reasoning_effort").and_then(Value::as_str),
                if p.name == "openai" {
                    Some("low")
                } else {
                    None
                }
            );
        }
    }

    #[test]
    fn chat_response_uses_first_choice() {
        let response =
            json!({"choices":[{"message":{"content":"first"}},{"message":{"content":"second"}}]});
        for p in PROVIDERS {
            assert_eq!(p.parse_response(&response.to_string()).unwrap(), "first");
        }
    }

    #[test]
    fn malformed_or_missing_content_is_an_error() {
        for response in [
            "not JSON",
            "{} ",
            r#"{"choices":[]}"#,
            r#"{"choices":[{"message":{"content":null}}]}"#,
        ] {
            assert!(PROVIDERS[0].parse_response(response).is_err());
        }
    }
}
