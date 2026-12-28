//! AI services on the internet, used only with the user's own key and only
//! through a [`Permit`].

use crate::{
    net::{self, Body, Permit, Reply},
    settings::Service,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};

const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Room for a rewritten passage and the thinking some models do first.
const LONGEST_REPLY: u32 = 8192;

/// The host that sees the user's IP address and data, for asking permission.
pub fn host(service: &Service) -> Result<String> {
    ensure!(
        !service.url.is_empty(),
        "choose an AI service in the settings first"
    );
    Ok(net::address(&service.url)?.1)
}

/// Writes down a 16 kHz mono WAV.
pub fn transcribe(
    permit: &Permit,
    service: &Service,
    key: &str,
    wav: &[u8],
    lang: &str,
    names: &[String],
) -> Result<String> {
    ensure!(
        service.kind != "anthropic",
        "this service cannot write down speech; choose another one in the settings"
    );
    let call = Call::new(permit, service, key)?;
    // OpenAI's newer speech model takes a list of languages instead.
    let language = if service.model.contains("gpt-transcribe") {
        "languages[]"
    } else {
        "language"
    };
    let names = names.join(", ");
    let mut fields = vec![
        ("model", service.model.as_str()),
        ("response_format", "json"),
        (language, lang),
    ];
    if !names.is_empty() {
        fields.push(("prompt", &names));
    }
    let send = |fields: &[(&str, &str)]| {
        call.send(
            "audio/transcriptions",
            Body::Form {
                fields,
                name: "speech.wav",
                kind: "audio/wav",
                data: wav,
            },
        )
    };
    let mut reply = send(&fields)?;
    // Not every service takes a prompt; the names are only a hint.
    if !names.is_empty()
        && matches!(reply.status, 400 | 422)
        && reply.error_message().contains("prompt")
    {
        fields.pop();
        reply = send(&fields)?;
    }
    let answer = call.answer(reply)?;
    let text = answer["text"].as_str().with_context(|| call.not_usable())?;
    Ok(text.trim().to_string())
}

/// Asks a language model for one JSON answer in the shape of `schema`.
pub fn ask(
    permit: &Permit,
    service: &Service,
    key: &str,
    system: &str,
    user: &str,
    schema: &Value,
) -> Result<Value> {
    let call = Call::new(permit, service, key)?;
    let answer = if service.kind == "anthropic" {
        anthropic(&call, system, user, schema)?
    } else {
        openai(&call, system, user, schema)?
    };
    ensure!(answer.is_object(), call.not_usable());
    Ok(answer)
}

fn openai(call: &Call, system: &str, user: &str, schema: &Value) -> Result<Value> {
    let send = |system: &str, format: Value| {
        let body = json!({
            "model": call.service.model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
            "response_format": format,
        });
        call.send("chat/completions", Body::Json(&body))
    };
    let shaped =
        json!({ "type": "json_schema", "json_schema": { "name": "answer", "schema": schema } });
    let mut reply = send(system, shaped)?;
    // Many services and models only know the looser form.
    if matches!(reply.status, 400 | 422) {
        let system = format!(
            "{system}\n\nAnswer with one JSON object that matches this JSON schema:\n{schema}"
        );
        reply = send(&system, json!({ "type": "json_object" }))?;
    }
    let answer = call.answer(reply)?;
    let choice = &answer["choices"][0];
    ensure!(choice["finish_reason"] != "length", call.cut_off());
    let text = choice["message"]["content"]
        .as_str()
        .with_context(|| call.not_usable())?
        .trim();
    // Some models fence their JSON although they were told not to.
    let text = text
        .strip_prefix("```")
        .and_then(|t| t.strip_suffix("```"))
        .map_or(text, |t| t.trim_start_matches("json"));
    serde_json::from_str(text).map_err(|_| anyhow!(call.not_usable()))
}

fn anthropic(call: &Call, system: &str, user: &str, schema: &Value) -> Result<Value> {
    let send = |system: &str, choice: Value| {
        let body = json!({
            "model": call.service.model,
            "max_tokens": LONGEST_REPLY,
            "system": system,
            "messages": [{ "role": "user", "content": user }],
            "tools": [{ "name": "answer", "description": "Gives the answer.", "input_schema": schema }],
            "tool_choice": choice,
        });
        call.send("messages", Body::Json(&body))
    };
    let mut reply = send(system, json!({ "type": "tool", "name": "answer" }))?;
    // Some models refuse to be forced to call a tool; they are asked to.
    if reply.status == 400 {
        let system = format!("{system}\n\nAnswer by calling the tool `answer`.");
        reply = send(&system, json!({ "type": "auto" }))?;
    }
    let mut answer = call.answer(reply)?;
    ensure!(answer["stop_reason"] != "max_tokens", call.cut_off());
    let content = answer["content"].as_array_mut();
    let block = content
        .into_iter()
        .flatten()
        .find(|b| b["type"] == "tool_use")
        .with_context(|| call.not_usable())?;
    Ok(block["input"].take())
}

/// One service, ready to be asked.
struct Call<'a> {
    permit: &'a Permit,
    service: &'a Service,
    key: &'a str,
    host: String,
}

impl<'a> Call<'a> {
    fn new(permit: &'a Permit, service: &'a Service, key: &'a str) -> Result<Call<'a>> {
        let host = host(service)?;
        ensure!(
            !service.model.is_empty(),
            "choose a model for this service in the settings"
        );
        // Services on this computer mostly want none.
        ensure!(
            !key.is_empty() || net::loopback(&host),
            "add your API key for {host} in the settings"
        );
        Ok(Call {
            permit,
            service,
            key,
            host,
        })
    }

    fn send(&self, path: &str, body: Body) -> Result<Reply> {
        let url = format!("{}/{path}", self.service.url.trim_end_matches('/'));
        let bearer = format!("Bearer {}", self.key);
        let mut headers = Vec::new();
        if self.service.kind == "anthropic" {
            headers.push(("anthropic-version", ANTHROPIC_VERSION));
            if !self.key.is_empty() {
                headers.push(("x-api-key", self.key));
            }
        } else if !self.key.is_empty() {
            headers.push(("Authorization", &bearer));
        }
        self.permit.post(&url, &headers, body)
    }

    /// The JSON of a good answer, or what went wrong in plain words.
    fn answer(&self, reply: Reply) -> Result<Value> {
        let host = &self.host;
        if (200..300).contains(&reply.status) {
            return serde_json::from_slice(&reply.body).map_err(|_| anyhow!(self.not_usable()));
        }
        let mut said = reply.error_message();
        if !self.key.is_empty() {
            said = said.replace(self.key, "…");
        }
        let lower = said.to_lowercase();
        let says = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        match reply.status {
            // Their words are left out: they often repeat part of the key.
            401 | 403 => bail!("{host} did not accept your API key; check it in the settings"),
            402 => bail!(self.no_credit()),
            400 | 429 if says(&["quota", "credit", "billing"]) => bail!(self.no_credit()),
            429 => bail!("too many requests to {host}; wait a moment and try again"),
            400 | 404 | 422
                if says(&["model"]) && says(&["not found", "not_found", "not exist", "invalid model", "unknown"]) =>
            {
                bail!(
                    "{host} does not know the model “{}”; choose another one in the settings",
                    self.service.model
                )
            }
            404 => bail!(
                "{host} found nothing at this address; check the address and the model in the settings"
            ),
            300..400 => bail!(
                "{host} sent the request on to another address, which VocalInk does not follow; check the address in the settings"
            ),
            500.. => bail!("{host} has a problem right now; try again later"),
            status => bail!("{host} refused the request ({status}): {said}"),
        }
    }

    fn no_credit(&self) -> String {
        format!(
            "your account at {} has no credit left; add some on the service's website",
            self.host
        )
    }

    fn cut_off(&self) -> String {
        format!(
            "the answer of {} was cut off; try a shorter passage",
            self.host
        )
    }

    fn not_usable(&self) -> String {
        format!(
            "{} gave an answer VocalInk cannot use; try another model",
            self.host
        )
    }
}
