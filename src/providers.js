// Known OpenAI-compatible providers, for the "Connect an integration" picker.
export const PROVIDERS = [
  // ---- popular ----
  { id: "tokenharbor", name: "TokenHarbor", baseUrl: "https://tokenharbor.ai/v1", env: ["OPENAI_API_KEY", "PINE_API_KEY"], popular: true },
  { id: "openai", name: "OpenAI", baseUrl: "https://api.openai.com/v1", env: ["OPENAI_API_KEY"], popular: true },
  { id: "opencode-zen", name: "OpenCode Zen", baseUrl: "https://opencode.ai/zen/v1", env: ["OPENCODE_API_KEY"], popular: true },
  { id: "kilo", name: "Kilo Gateway", baseUrl: "https://ai-gateway.kilo.ai/api/v1", env: ["KILO_API_KEY", "KILOCODE_API_KEY"], popular: true },
  { id: "openrouter", name: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", env: ["OPENROUTER_API_KEY"], popular: true },
  { id: "vercel", name: "Vercel AI Gateway", baseUrl: "https://ai-gateway.vercel.sh/v1", env: ["AI_GATEWAY_API_KEY"], popular: true },
  { id: "requesty", name: "Requesty", baseUrl: "https://router.requesty.ai/v1", env: ["REQUESTY_API_KEY"], popular: true },
  { id: "gemini", name: "Gemini API key", baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai", env: ["GEMINI_API_KEY", "GOOGLE_API_KEY"], popular: true },
  { id: "anthropic", name: "Anthropic", baseUrl: "https://api.anthropic.com/v1", env: ["ANTHROPIC_API_KEY"], popular: true, note: "needs an OpenAI-compatible proxy" },
  { id: "github-copilot", name: "GitHub Copilot", baseUrl: "https://api.githubcopilot.com", env: ["GITHUB_TOKEN", "GITHUB_COPILOT_TOKEN"], popular: true },
  { id: "ollama", name: "Ollama (local)", baseUrl: "http://localhost:11434/v1", env: [], popular: true, noKey: true },
  { id: "lmstudio", name: "LM Studio (local)", baseUrl: "http://localhost:1234/v1", env: [], popular: true, noKey: true },

  // ---- services ----
  { id: "302ai", name: "302.AI", baseUrl: "https://api.302.ai/v1", env: ["AI302_API_KEY"] },
  { id: "abacus", name: "Abacus", baseUrl: "https://routellm.abacus.ai/v1", env: ["ABACUS_API_KEY"] },
  { id: "ai21", name: "AI21", baseUrl: "https://api.ai21.com/studio/v1", env: ["AI21_API_KEY"] },
  { id: "baseten", name: "Baseten", baseUrl: "https://bridge.baseten.co/v1/direct", env: ["BASETEN_API_KEY"] },
  { id: "cerebras", name: "Cerebras", baseUrl: "https://api.cerebras.ai/v1", env: ["CEREBRAS_API_KEY"] },
  { id: "chutes", name: "Chutes", baseUrl: "https://llm.chutes.ai/v1", env: ["CHUTES_API_KEY"] },
  { id: "cohere", name: "Cohere", baseUrl: "https://api.cohere.ai/compatibility/v1", env: ["COHERE_API_KEY"] },
  { id: "deepinfra", name: "DeepInfra", baseUrl: "https://api.deepinfra.com/v1/openai", env: ["DEEPINFRA_API_KEY"] },
  { id: "deepseek", name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", env: ["DEEPSEEK_API_KEY"] },
  { id: "featherless", name: "Featherless", baseUrl: "https://api.featherless.ai/v1", env: ["FEATHERLESS_API_KEY"] },
  { id: "fireworks", name: "Fireworks", baseUrl: "https://api.fireworks.ai/inference/v1", env: ["FIREWORKS_API_KEY"] },
  { id: "friendli", name: "Friendli", baseUrl: "https://api.friendli.ai/serverless/v1", env: ["FRIENDLI_TOKEN"] },
  { id: "groq", name: "Groq", baseUrl: "https://api.groq.com/openai/v1", env: ["GROQ_API_KEY"] },
  { id: "hyperbolic", name: "Hyperbolic", baseUrl: "https://api.hyperbolic.xyz/v1", env: ["HYPERBOLIC_API_KEY"] },
  { id: "lambda", name: "Lambda", baseUrl: "https://api.lambdalabs.com/v1", env: ["LAMBDA_API_KEY"] },
  { id: "mistral", name: "Mistral", baseUrl: "https://api.mistral.ai/v1", env: ["MISTRAL_API_KEY"] },
  { id: "minimax", name: "MiniMax", baseUrl: "https://api.minimax.chat/v1", env: ["MINIMAX_API_KEY"] },
  { id: "moonshot", name: "Moonshot (Kimi)", baseUrl: "https://api.moonshot.ai/v1", env: ["MOONSHOT_API_KEY"] },
  { id: "nebius", name: "Nebius", baseUrl: "https://api.studio.nebius.ai/v1", env: ["NEBIUS_API_KEY"] },
  { id: "novita", name: "Novita", baseUrl: "https://api.novita.ai/v3/openai", env: ["NOVITA_API_KEY"] },
  { id: "nvidia", name: "NVIDIA NIM", baseUrl: "https://integrate.api.nvidia.com/v1", env: ["NVIDIA_API_KEY"] },
  { id: "parasail", name: "Parasail", baseUrl: "https://api.parasail.io/v1", env: ["PARASAIL_API_KEY"] },
  { id: "perplexity", name: "Perplexity", baseUrl: "https://api.perplexity.ai", env: ["PERPLEXITY_API_KEY"] },
  { id: "qwen", name: "Qwen (DashScope)", baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", env: ["DASHSCOPE_API_KEY"] },
  { id: "sambanova", name: "SambaNova", baseUrl: "https://api.sambanova.ai/v1", env: ["SAMBANOVA_API_KEY"] },
  { id: "together", name: "Together AI", baseUrl: "https://api.together.xyz/v1", env: ["TOGETHER_API_KEY"] },
  { id: "upstage", name: "Upstage", baseUrl: "https://api.upstage.ai/v1/solar", env: ["UPSTAGE_API_KEY"] },
  { id: "venice", name: "Venice", baseUrl: "https://api.venice.ai/api/v1", env: ["VENICE_API_KEY"] },
  { id: "xai", name: "xAI", baseUrl: "https://api.x.ai/v1", env: ["XAI_API_KEY"] },
  { id: "siliconflow", name: "SiliconFlow", baseUrl: "https://api.siliconflow.cn/v1", env: ["SILICONFLOW_API_KEY"] },
  { id: "zai", name: "Z.AI (GLM)", baseUrl: "https://api.z.ai/api/paas/v4", env: ["ZAI_API_KEY", "ZHIPU_API_KEY"] },
  { id: "ark", name: "Volcengine Ark (Doubao)", baseUrl: "https://ark.cn-beijing.volces.com/api/v3", env: ["ARK_API_KEY"] },
  { id: "qianfan", name: "Baidu Qianfan", baseUrl: "https://qianfan.baidubce.com/v2", env: ["QIANFAN_API_KEY"] },
  { id: "hunyuan", name: "Tencent Hunyuan", baseUrl: "https://api.hunyuan.cloud.tencent.com/v1", env: ["HUNYUAN_API_KEY"] },
  { id: "stepfun", name: "StepFun", baseUrl: "https://api.stepfun.com/v1", env: ["STEPFUN_API_KEY"] },
  { id: "yi", name: "01.AI (Yi)", baseUrl: "https://api.lingyiwanwu.com/v1", env: ["YI_API_KEY"] },
  { id: "gmi", name: "GMI Cloud", baseUrl: "https://api.gmicloud.ai/v1", env: ["GMI_API_KEY"] },
  { id: "kluster", name: "Kluster.ai", baseUrl: "https://api.kluster.ai/v1", env: ["KLUSTER_API_KEY"] },
  { id: "aimlapi", name: "AI/ML API", baseUrl: "https://api.aimlapi.com/v1", env: ["AIMLAPI_KEY"] },
  { id: "unify", name: "Unify", baseUrl: "https://api.unify.ai/v0", env: ["UNIFY_API_KEY"] },
  { id: "ovh", name: "OVHcloud", baseUrl: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1", env: ["OVH_AI_KEY"] },
  { id: "scaleway", name: "Scaleway", baseUrl: "https://api.scaleway.ai/v1", env: ["SCALEWAY_API_KEY"] },
  { id: "portkey", name: "Portkey", baseUrl: "https://api.portkey.ai/v1", env: ["PORTKEY_API_KEY"] },
  { id: "helicone", name: "Helicone AI Gateway", baseUrl: "https://ai-gateway.helicone.ai/v1", env: ["HELICONE_API_KEY"] },
  { id: "github-models", name: "GitHub Models", baseUrl: "https://models.inference.ai.azure.com", env: ["GITHUB_TOKEN"] },
  { id: "codestral", name: "Mistral Codestral", baseUrl: "https://codestral.mistral.ai/v1", env: ["CODESTRAL_API_KEY", "MISTRAL_API_KEY"] },
  { id: "sarvam", name: "Sarvam", baseUrl: "https://api.sarvam.ai/v1", env: ["SARVAM_API_KEY"] },
  { id: "arcee", name: "Arcee", baseUrl: "https://api.arcee.ai/api/v1", env: ["ARCEE_API_KEY"] },
  { id: "litellm", name: "LiteLLM (self-hosted)", baseUrl: "http://localhost:4000/v1", env: ["LITELLM_API_KEY"], noKey: true },
  { id: "vllm", name: "vLLM (self-hosted)", baseUrl: "http://localhost:8000/v1", env: [], noKey: true },
  { id: "llamacpp", name: "llama.cpp server", baseUrl: "http://localhost:8080/v1", env: [], noKey: true },
  { id: "xinference", name: "Xinference", baseUrl: "http://localhost:9997/v1", env: [], noKey: true },
  { id: "jan", name: "Jan (local)", baseUrl: "http://localhost:1337/v1", env: [], noKey: true },
  { id: "zhipu", name: "Zhipu GLM", baseUrl: "https://open.bigmodel.cn/api/paas/v4", env: ["ZHIPU_API_KEY"] }
];

export function providerStatus(p, config) {
  const envHit = (p.env || []).find((e) => process.env[e]);
  const current = Boolean(config.baseUrl && p.baseUrl && norm(config.baseUrl) === norm(p.baseUrl));
  return {
    current,
    envVar: envHit || "",
    connected: current || Boolean(envHit),
    hint: current ? "current" : envHit ? `$${envHit}` : p.noKey ? "no key needed" : p.env && p.env[0] ? `$${p.env[0]}` : ""
  };
}

const norm = (u) => String(u).replace(/\/+$/, "").toLowerCase();
