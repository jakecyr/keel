//! The interpreter's entire test environment belongs to one case.
use super::{EResult, Fault, Val};
use crate::syntax::Fixture;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const LIMIT: usize = 1 << 20;
type Response = Result<String, String>;

struct Reply {
    at: usize,
    key: [String; 4],
    answer: Response,
}

#[derive(Default)]
pub(super) struct Host {
    fixtures: Vec<Fixture>,
    files: BTreeMap<String, String>,
    denied: BTreeSet<String>,
    vars: BTreeMap<String, String>,
    replies: VecDeque<Reply>,
    requests: usize,
    bytes: usize,
    output: String,
}
impl Host {
    pub(super) fn new(fixtures: &[Fixture]) -> Self {
        Self {
            fixtures: fixtures.to_owned(),
            ..Self::default()
        }
    }
    pub(super) fn handles(&self, effect: &str) -> bool {
        self.fixtures.iter().any(|f| f.effects().contains(&effect))
    }
    fn charge(&mut self, value: &str, at: usize) -> EResult<()> {
        self.bytes += value.len();
        if value.len() > LIMIT || self.bytes > 4 * LIMIT {
            return Err(Fault::limit("resource_limit", at));
        }
        Ok(())
    }
    fn key(&mut self, key: &str, env: bool, at: usize) -> EResult<()> {
        let exists = if env {
            self.vars.contains_key(key)
        } else {
            self.files.contains_key(key) || self.denied.contains(key)
        };
        if !exists {
            let count = if env {
                self.vars.len()
            } else {
                self.files.len()
                    + self
                        .denied
                        .iter()
                        .filter(|k| !self.files.contains_key(*k))
                        .count()
            };
            if count == 128 {
                return Err(Fault::limit("resource_limit", at));
            }
            self.charge(key, at)?;
        }
        Ok(())
    }
    pub(super) fn finish(&self) -> EResult<()> {
        if let Some(reply) = self.replies.front() {
            return Err(Fault::failed("unused_network_reply", reply.at));
        }
        Ok(())
    }
    pub(super) fn call(&mut self, name: &str, args: &[Val], at: usize) -> EResult<Val> {
        let text = |i: usize| args[i].text();
        Ok(match name {
            "test.file" | "test.set_env" => {
                let env = name == "test.set_env";
                self.key(text(0)?, env, at)?;
                self.charge(text(1)?, at)?;
                let map = if env { &mut self.vars } else { &mut self.files };
                map.insert(text(0)?.into(), text(1)?.into());
                Val::Unit
            }
            "test.deny_write" => {
                self.key(text(0)?, false, at)?;
                self.denied.insert(text(0)?.into());
                Val::Unit
            }
            "fs.read_text" => Val::TextResult(
                self.files
                    .get(text(0)?)
                    .cloned()
                    .ok_or_else(|| "file read failed".into()),
            ),
            "env.get" => Val::TextResult(
                self.vars
                    .get(text(0)?)
                    .cloned()
                    .ok_or_else(|| "environment variable not set".into()),
            ),
            "fs.write_text" => {
                let (key, data) = (text(0)?, text(1)?);
                if key.is_empty() || key.len() > 4096 || key.contains('\0') || data.len() > LIMIT {
                    Val::Result(Err("invalid write path or text exceeds 1 MiB".into()))
                } else if self.denied.contains(key) {
                    Val::Result(Err("write denied".into()))
                } else {
                    self.key(key, false, at)?;
                    self.charge(data, at)?;
                    self.files.insert(key.into(), data.into());
                    Val::Result(Ok(data.len() as i64))
                }
            }
            "io.println" => {
                if self.output.len() + text(0)?.len() >= LIMIT {
                    return Err(Fault::limit("resource_limit", at));
                }
                self.output.push_str(text(0)?);
                self.output.push('\n');
                Val::Unit
            }
            "test.stdout" => Val::Text(self.output.clone()),
            "test.reply" | "test.post_reply" => {
                let key = if name == "test.reply" {
                    [text(0)?, text(1)?, text(2)?, ""]
                } else {
                    ["POST", text(0)?, text(1)?, text(2)?]
                };
                let Val::TextResult(answer) = &args[3] else {
                    unreachable!()
                };
                if self.requests == 128 {
                    return Err(Fault::limit("resource_limit", at));
                }
                self.requests += 1;
                for part in key {
                    self.charge(part, at)?;
                }
                self.charge(
                    match answer {
                        Ok(s) | Err(s) => s,
                    },
                    at,
                )?;
                self.replies.push_back(Reply {
                    key: key.map(String::from),
                    at,
                    answer: answer.clone(),
                });
                Val::Unit
            }
            _ => {
                let address;
                let key = match name {
                    "http.get" => ["GET", text(0)?, "", ""],
                    "http.post_json" | "http.post_json_timeout" => {
                        if name.ends_with("_timeout") && !(1..=120000).contains(&args[3].integer()?)
                        {
                            return Ok(Val::TextResult(Err(
                                "HTTP timeout must be 1..120000 milliseconds".into(),
                            )));
                        }
                        if crate::stdlib::json_parse(text(1)?).is_err() {
                            return Ok(Val::TextResult(Err("invalid JSON".into())));
                        }
                        if text(2)?.len() > 8192 || text(2)?.contains(['\0', '\r', '\n']) {
                            return Ok(Val::TextResult(Err("invalid bearer token".into())));
                        }
                        ["POST", text(0)?, text(1)?, text(2)?]
                    }
                    "websocket.exchange" => ["WS", text(0)?, text(1)?, ""],
                    "tcp.exchange" | "udp.exchange" => {
                        address = format!("{}:{}", text(0)?, args[1].integer()?);
                        [
                            if name.starts_with("tcp") {
                                "TCP"
                            } else {
                                "UDP"
                            },
                            &address,
                            text(2)?,
                            "",
                        ]
                    }
                    _ => return Err(Fault::failed("unsupported_fixture_call", at)),
                };
                let reply = self
                    .replies
                    .pop_front()
                    .ok_or_else(|| Fault::failed("unexpected_network_request", at))?;
                if reply.key != key {
                    return Err(Fault::failed("network_request_mismatch", at));
                }
                Val::TextResult(reply.answer)
            }
        })
    }
}
