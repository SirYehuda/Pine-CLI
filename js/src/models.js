// Models offered by an OpenAI-compatible endpoint, with their owner as the provider.
export async function fetchModelInfo(config) {
  const base = (config.baseUrl || "").replace(/\/+$/, "");
  const res = await fetch(`${base}/models`, {
    headers: config.apiKey ? { Authorization: `Bearer ${config.apiKey}` } : {}
  });
  const text = await res.text();
  let data;
  try { data = JSON.parse(text); } catch { throw new Error(`HTTP ${res.status}: ${text.slice(0, 200)}`); }
  if (!res.ok) throw new Error(data?.error?.message || `HTTP ${res.status}`);
  const list = Array.isArray(data) ? data : (data.data || data.models || []);
  return list.map((m) => {
    if (typeof m === "string") return { id: m, provider: "" };
    const id = m.id || m.name || "";
    return { id, provider: m.owned_by || m.provider || m.owner || "", context: m.context_length || null };
  }).filter((m) => m.id);
}

export async function fetchModels(config) {
  return (await fetchModelInfo(config)).map((m) => m.id);
}

// Print the model list, marking the active one, numbered so `/model 3` works.
export function printModels(models, current) {
  const width = String(models.length).length;
  return models.map((m, i) => {
    const n = String(i + 1).padStart(width, " ");
    const mark = m === current ? "*" : " ";
    return `${mark} ${n}. ${m}${m === current ? "  (current)" : ""}`;
  }).join("\n");
}
