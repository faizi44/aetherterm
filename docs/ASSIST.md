# Aether Assist

Ask about a command, or about what went wrong with the last one, without leaving
the prompt. `Cmd+I` on a Mac, `Ctrl+Shift+I` elsewhere. In the menus it is called
**Ask AI**.

It is off until you turn it on, and nothing is sent before that.

## Set it up

Open the settings with `Cmd+,` and choose one of these. Save, and click back into
AetherTerm.

### A model on your own computer

Nothing leaves your computer. This example is for [Ollama](https://ollama.com); any
server that speaks the OpenAI format works, also over HTTPS elsewhere.

```toml
[ai]
enabled = true
provider = "openai-compatible"
endpoint = "http://localhost:11434/v1"
model = "your-model"
```

If the server wants a key, put it into an environment variable and name that variable
with `api_key_env`.

### Claude

```toml
[ai]
enabled = true
```

Set `ANTHROPIC_API_KEY` before starting AetherTerm. Without a key, sign in with
`ant auth login` and start it with
`ANTHROPIC_AUTH_TOKEN="$(ant auth print-credentials --access-token)"`. Anthropic bills
your account for what you use.

## What is sent

- Your question
- Your operating system and the name of your shell
- The last command, its exit status and the end of its output, up to 8 KB. `Tab`
  leaves these out

You see the exact text first and confirm it with Enter. Likely passwords and keys are
masked, but not every secret can be recognised: read before you send.

## What comes back

A short explanation, and a command if one helps. The command is typed at your prompt
and never runs by itself. Suggestions with several lines or hidden characters are
dropped.

## Status

Tested against a stand-in server, not with a real model yet. More about the
safeguards: [Security](SECURITY.md).
