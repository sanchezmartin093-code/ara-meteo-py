<script>
  import { onMount, tick } from "svelte";

  let {
    pickedPoint = null,
    activeSavedDept = null,
    activeHour = 0,
    layer = "threat",
  } = $props();

  const STORAGE_KEY = "ara_assistant_session_v1";
  const UI_EN =
    typeof navigator !== "undefined" && navigator.language?.toLowerCase().startsWith("en");
  const T = UI_EN
    ? {
        fab: "Assistant",
        title: "Ára Alert Assistant",
        subtitle: "FAQ + active point/hour · experimental",
        context: "Context",
        welcome:
          "Hi. I can explain how Ára Alert works and interpret the selected point/hour. I am experimental and not an official DMH-DINAC service.",
        placeholder: "Ask in English or español…",
        send: "Send",
        clear: "Clear",
        close: "Close",
        typing: "Thinking…",
        loading: "Loading history…",
        fallback: "Local FAQ",
        ai: "AI",
        footer:
          "NOT OFFICIAL DMH-DINAC · Experimental answers; check /faq/ and official warnings.",
        retention: "Conversation stored for 30 days. You can clear it at any time.",
        clearConfirm: "Clear the conversation?",
        error: "Could not get a reply. Please try again.",
        errorHistory: "Could not load the conversation history.",
        prompts: [
          "Will it rain here?",
          "What does convection mean?",
          "How do I read the map?",
          "Is this an official warning?",
        ],
      }
    : {
        fab: "Asistente",
        title: "Asistente Ára Alert",
        subtitle: "FAQ + punto/hora activo · experimental",
        context: "Contexto",
        welcome:
          "Hola. Puedo explicarte cómo funciona Ára Alert e interpretar el punto y la hora seleccionados. Soy experimental y no soy un servicio oficial de la DMH-DINAC.",
        placeholder: "Preguntá en español o English…",
        send: "Enviar",
        clear: "Borrar",
        close: "Cerrar",
        typing: "Pensando…",
        loading: "Cargando historial…",
        fallback: "FAQ local",
        ai: "IA",
        footer:
          "NO OFICIAL DMH-DINAC · Respuestas experimentales; verificá /faq/ y los avisos oficiales.",
        retention: "Conversación guardada 30 días. Podés borrarla cuando quieras.",
        clearConfirm: "¿Borrar la conversación?",
        error: "No se pudo obtener respuesta. Reintentá.",
        errorHistory: "No se pudo cargar el historial de la conversación.",
        prompts: [
          "¿Va a llover aquí?",
          "¿Qué significa convección?",
          "¿Cómo leo el mapa?",
          "¿Es un aviso oficial?",
        ],
      };

  let sessionId = $state("");
  let open = $state(false);
  let collapsed = $state(false);
  let messages = $state([]);
  let input = $state("");
  let sending = $state(false);
  let loadingHistory = $state(false);
  let historyLoaded = $state(false);
  let errorMsg = $state("");
  let statusInfo = $state(null);
  let listEl = $state(null);
  let inputEl = $state(null);
  let loadingPanel = $state(false);

  const LAYER_NAMES = {
    threat: UI_EN ? "Combined threat" : "Amenaza",
    rain: UI_EN ? "Rain" : "Lluvia",
    storm: UI_EN ? "Storms" : "Tormentas",
    wind_gust: UI_EN ? "Wind" : "Viento",
    hail_proxy: UI_EN ? "Hail" : "Granizo",
    flash_flood: UI_EN ? "Raudal" : "Raudal",
  };

  function makeSessionId() {
    try {
      if (typeof crypto !== "undefined" && crypto.randomUUID) return crypto.randomUUID();
    } catch {
      /* fall through */
    }
    return `s_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 12)}`;
  }

  function readSessionId() {
    try {
      const existing = localStorage.getItem(STORAGE_KEY);
      if (existing && /^[A-Za-z0-9_-]{8,80}$/.test(existing)) return existing;
      const id = makeSessionId();
      localStorage.setItem(STORAGE_KEY, id);
      return id;
    } catch {
      return makeSessionId();
    }
  }

  onMount(() => {
    sessionId = readSessionId();
  });

  const activePlace = $derived.by(() => {
    if (pickedPoint && Number.isFinite(Number(pickedPoint.lon)) && Number.isFinite(Number(pickedPoint.lat))) {
      return {
        lon: Number(pickedPoint.lon),
        lat: Number(pickedPoint.lat),
        label: pickedPoint.label || (UI_EN ? "Selected point" : "Punto seleccionado"),
      };
    }
    if (
      activeSavedDept &&
      Number.isFinite(Number(activeSavedDept.lon)) &&
      Number.isFinite(Number(activeSavedDept.lat))
    ) {
      return {
        lon: Number(activeSavedDept.lon),
        lat: Number(activeSavedDept.lat),
        label: activeSavedDept.name || "Asunción",
      };
    }
    return { lon: -57.635, lat: -25.282, label: "Asunción" };
  });
  const contextLabel = $derived(
    `${activePlace.label} · +${activeHour} h · ${LAYER_NAMES[layer] || layer}`
  );
  const configured = $derived(statusInfo ? Boolean(statusInfo.configured) : null);

  async function scrollToBottom() {
    await tick();
    if (listEl) listEl.scrollTop = listEl.scrollHeight;
  }

  async function loadHistory() {
    if (!sessionId || loadingHistory) return;
    loadingHistory = true;
    errorMsg = "";
    try {
      const res = await fetch(`/api/assistant/history?session_id=${encodeURIComponent(sessionId)}`, {
        cache: "no-store",
      });
      if (res.ok) {
        const data = await res.json();
        if (Array.isArray(data?.messages)) {
          messages = data.messages.map((m) => ({
            role: m.role,
            content: m.content,
            created_utc: m.created_utc || "",
            source: m.source || (m.role === "user" ? "user" : "ai"),
          }));
        }
        historyLoaded = true;
        await scrollToBottom();
      } else {
        errorMsg = T.errorHistory;
      }
    } catch {
      errorMsg = T.errorHistory;
    } finally {
      loadingHistory = false;
    }
  }

  async function loadStatus() {
    if (statusInfo || loadingPanel) return;
    loadingPanel = true;
    try {
      const res = await fetch("/api/assistant/status", { cache: "no-store" });
      if (res.ok) statusInfo = await res.json();
    } catch {
      /* optional metadata */
    } finally {
      loadingPanel = false;
    }
  }

  async function togglePanel() {
    open = !open;
    if (!open) return;
    await tick();
    inputEl?.focus();
    void loadStatus();
    if (!historyLoaded && !loadingHistory) void loadHistory();
  }

  function closePanel() {
    open = false;
  }

  async function clearConversation() {
    if (sending) return;
    const oldId = sessionId;
    sessionId = makeSessionId();
    try {
      localStorage.setItem(STORAGE_KEY, sessionId);
    } catch {
      /* private mode */
    }
    messages = [];
    errorMsg = "";
    historyLoaded = true;
    try {
      await fetch("/api/assistant/reset", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ session_id: oldId }),
      });
    } catch {
      /* local view cleared even if the network is down */
    }
  }

  async function sendMessage(raw) {
    const text = String(raw ?? input).trim();
    if (!text || sending || !sessionId) return;
    if (loadingHistory) await loadHistory();
    const previous = messages;
    const optimistic = {
      role: "user",
      content: text,
      created_utc: new Date().toISOString(),
      source: "user",
    };
    messages = [...previous, optimistic];
    input = "";
    errorMsg = "";
    sending = true;
    await scrollToBottom();
    try {
      const res = await fetch("/api/assistant/chat", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          session_id: sessionId,
          message: text,
          context: {
            lon: activePlace.lon,
            lat: activePlace.lat,
            hour: activeHour,
            layer,
            place_label: activePlace.label,
          },
        }),
      });
      let data = null;
      try {
        data = await res.json();
      } catch {
        /* non-JSON error */
      }
      if (!res.ok || !data?.ok) {
        messages = previous;
        input = text;
        if (res.status === 429) {
          errorMsg =
            data?.message ||
            (UI_EN
              ? "Too many requests. Please wait a moment and try again."
              : "Demasiadas consultas. Esperá un momento y volvé a intentar.");
        } else {
          errorMsg = data?.message || T.error;
        }
        return;
      }
      messages = [
        ...messages,
        {
          role: "assistant",
          content: data.reply || "",
          created_utc: data.created_utc || new Date().toISOString(),
          source: data.source || "ai",
        },
      ];
      await scrollToBottom();
    } catch {
      messages = previous;
      input = text;
      errorMsg = T.error;
    } finally {
      sending = false;
      await scrollToBottom();
    }
  }

  function handleSubmit(event) {
    event.preventDefault();
    void sendMessage();
  }

  function handleKeydown(event) {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      void sendMessage();
    } else if (event.key === "Escape") {
      closePanel();
    }
  }

  function timeLabel(iso) {
    if (!iso) return "";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return "";
    try {
      return d.toLocaleTimeString(UI_EN ? "en-US" : "es-PY", {
        hour: "2-digit",
        minute: "2-digit",
        timeZone: "America/Asuncion",
      });
    } catch {
      return "";
    }
  }
</script>

<div class="assistant-fab-wrap" class:collapsed>
  <button
    type="button"
    class="assistant-fab"
    class:open
    class:collapsed
    onclick={() => {
      if (collapsed) {
        collapsed = false;
      } else {
        togglePanel();
      }
    }}
    aria-label={open ? T.close : T.fab}
    aria-expanded={open}
    title={collapsed ? `Abrir ${T.fab}` : T.fab}
  >
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M21 12a8.5 8.5 0 0 1-8.5 8.5H7l-4 3v-5.2A8.5 8.5 0 1 1 21 12Z" />
      <path d="M8.5 10.5h7M8.5 14h4.5" />
    </svg>
    {#if !collapsed}
      <span>{T.fab}</span>
    {/if}
  </button>
  {#if !collapsed && !open}
    <button
      type="button"
      class="assistant-collapse-btn"
      onclick={(e) => {
        e.stopPropagation();
        collapsed = true;
      }}
      aria-label="Contraer botón de Asistente"
      title="Contraer Asistente"
    >×</button>
  {/if}
</div>

{#if open}
  <section class="assistant-panel" role="dialog" aria-modal="false" aria-label={T.title}>
    <header class="assistant-head">
      <div class="assistant-head-text">
        <strong>{T.title}</strong>
        <span>{T.subtitle}</span>
      </div>
      <div class="assistant-head-actions">
        <button
          type="button"
          class="assistant-icon-btn"
          onclick={clearConversation}
          disabled={sending || !messages.length}
          title={T.clear}
          aria-label={T.clear}
        >
          {T.clear}
        </button>
        <button
          type="button"
          class="assistant-icon-btn"
          onclick={closePanel}
          title={T.close}
          aria-label={T.close}
        >
          ✕
        </button>
      </div>
    </header>

    <div class="assistant-context" title={contextLabel}>
      <span class="assistant-context-dot" aria-hidden="true"></span>
      <span class="assistant-context-label">{T.context}:</span>
      <span class="assistant-context-value">{contextLabel}</span>
    </div>

    <div class="assistant-messages" bind:this={listEl} aria-live="polite">
      {#if loadingHistory && !messages.length}
        <div class="assistant-state">{T.loading}</div>
      {:else if !messages.length}
        <div class="assistant-welcome">
          <p>{T.welcome}</p>
          <div class="assistant-prompts">
            {#each T.prompts as prompt}
              <button type="button" class="assistant-prompt" onclick={() => sendMessage(prompt)}>
                {prompt}
              </button>
            {/each}
          </div>
        </div>
      {/if}
      {#each messages as msg, idx (idx)}
        <div class:user={msg.role === "user"} class="assistant-msg">
          <div class="assistant-bubble">
            <span class="assistant-msg-text">{msg.content}</span>
          </div>
          <div class="assistant-msg-meta">
            {#if msg.role === "assistant"}
              <span class:fallback={msg.source === "faq_fallback"} class="assistant-source">
                {msg.source === "faq_fallback" ? T.fallback : T.ai}
              </span>
            {/if}
            {#if timeLabel(msg.created_utc)}
              <span>{timeLabel(msg.created_utc)} PY</span>
            {/if}
          </div>
        </div>
      {/each}
      {#if sending}
        <div class="assistant-msg">
          <div class="assistant-bubble assistant-typing">
            <span></span><span></span><span></span>
            <em>{T.typing}</em>
          </div>
        </div>
      {/if}
      {#if errorMsg}
        <div class="assistant-error" role="alert">{errorMsg}</div>
      {/if}
    </div>

    <form class="assistant-form" onsubmit={handleSubmit}>
      <textarea
        bind:this={inputEl}
        bind:value={input}
        onkeydown={handleKeydown}
        rows="1"
        maxlength="1000"
        placeholder={T.placeholder}
        aria-label={T.placeholder}
        disabled={sending || loadingHistory}
      ></textarea>
      <button
        type="submit"
        class="assistant-send"
        disabled={sending || loadingHistory || !input.trim()}
        aria-label={T.send}
      >
        {T.send}
      </button>
    </form>

    <footer class="assistant-foot">
      <span>{T.footer}</span>
      <span class="assistant-foot-meta">
        {T.retention}
        {#if configured === true}
          · {statusInfo?.model || "OpenCode"}
        {:else if configured === false}
          · FAQ
        {/if}
      </span>
    </footer>
  </section>
{/if}

<style>
  .assistant-fab-wrap {
    position: fixed;
    right: 12px;
    left: auto;
    bottom: calc(140px + var(--safe-bottom));
    z-index: 18;
    display: inline-flex;
    flex-direction: row-reverse;
    align-items: center;
    gap: 5px;
  }
  .assistant-fab {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 9px 12px;
    border-radius: 999px;
    border: 1px solid rgba(148, 163, 184, 0.28);
    background: rgba(15, 23, 42, 0.62);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    color: #e2e8f0;
    font: 700 11.5px/1 var(--font-sans);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.45);
    cursor: pointer;
    transition: background 0.15s ease, border-color 0.15s ease, opacity 0.15s ease;
  }
  .assistant-fab:hover,
  .assistant-fab.open {
    background: #1e293b;
    border-color: var(--accent);
  }
  .assistant-fab.open {
    opacity: 0;
    pointer-events: none;
  }

  .assistant-panel {
    position: fixed;
    right: 12px;
    left: auto;
    bottom: calc(188px + var(--safe-bottom));
    z-index: 35;
    width: min(390px, calc(100vw - 24px));
    height: min(540px, calc(100dvh - 196px));
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border-radius: 16px;
    border: 1px solid var(--border-strong);
    background: var(--glass-strong);
    backdrop-filter: blur(16px);
    -webkit-backdrop-filter: blur(16px);
    box-shadow: 0 18px 50px rgba(0, 0, 0, 0.6);
    color: var(--text);
    font-family: var(--font-sans);
  }

  .assistant-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 12px 9px;
    border-bottom: 1px solid var(--border);
    background: rgba(15, 23, 42, 0.55);
  }
  .assistant-head-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .assistant-head-text strong {
    font-size: 13.5px;
    letter-spacing: -0.01em;
  }
  .assistant-head-text span {
    color: var(--muted);
    font-size: 10.5px;
  }
  .assistant-head-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }
  .assistant-icon-btn {
    border: 1px solid var(--border);
    background: var(--surface-elevated);
    color: var(--muted);
    border-radius: 8px;
    padding: 4px 7px;
    font: 600 10.5px/1.2 var(--font-sans);
    cursor: pointer;
  }
  .assistant-icon-btn:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .assistant-icon-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .assistant-context {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border);
    color: var(--muted);
    font-size: 10.5px;
    overflow: hidden;
  }
  .assistant-context-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }
  .assistant-context-label {
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    font-size: 9.5px;
  }
  .assistant-context-value {
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .assistant-messages {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 9px;
    user-select: text;
    overscroll-behavior: contain;
  }
  .assistant-state {
    color: var(--muted);
    font-size: 12px;
    text-align: center;
    padding: 12px 0;
  }
  .assistant-welcome p {
    margin: 0 0 9px;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }
  .assistant-prompts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .assistant-prompt {
    border: 1px solid rgba(91, 155, 213, 0.35);
    background: rgba(91, 155, 213, 0.1);
    color: #dbeafe;
    border-radius: 999px;
    padding: 5px 9px;
    font: 600 10.5px/1.2 var(--font-sans);
    cursor: pointer;
  }
  .assistant-prompt:hover {
    background: rgba(91, 155, 213, 0.2);
  }
  .assistant-msg {
    display: flex;
    flex-direction: column;
    gap: 3px;
    align-items: flex-start;
  }
  .assistant-msg.user {
    align-items: flex-end;
  }
  .assistant-bubble {
    max-width: 92%;
    padding: 8px 10px;
    border-radius: 12px 12px 12px 4px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text);
  }
  .assistant-msg.user .assistant-bubble {
    border-radius: 12px 12px 4px 12px;
    background: rgba(91, 155, 213, 0.2);
    border-color: rgba(91, 155, 213, 0.4);
  }
  .assistant-msg-text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .assistant-msg-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--subtle);
    font-size: 9.5px;
    padding: 0 2px;
  }
  .assistant-source {
    padding: 1px 5px;
    border-radius: 999px;
    background: rgba(91, 155, 213, 0.16);
    color: #93c5fd;
    font-weight: 700;
  }
  .assistant-source.fallback {
    background: rgba(212, 160, 60, 0.16);
    color: #fcd34d;
  }
  .assistant-typing {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }
  .assistant-typing span {
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: var(--accent);
    animation: assistant-dot 1s infinite ease-in-out;
  }
  .assistant-typing span:nth-child(2) { animation-delay: 0.15s; }
  .assistant-typing span:nth-child(3) { animation-delay: 0.3s; }
  .assistant-typing em {
    font-style: normal;
    color: var(--muted);
    font-size: 11px;
    margin-left: 5px;
  }
  @keyframes assistant-dot {
    0%, 80%, 100% { opacity: 0.25; transform: translateY(0); }
    40% { opacity: 1; transform: translateY(-2px); }
  }
  .assistant-error {
    border: 1px solid rgba(184, 50, 50, 0.5);
    background: rgba(184, 50, 50, 0.14);
    color: #fecaca;
    border-radius: 9px;
    padding: 7px 9px;
    font-size: 11px;
    line-height: 1.4;
  }

  .assistant-form {
    display: flex;
    align-items: flex-end;
    gap: 6px;
    padding: 8px 10px;
    border-top: 1px solid var(--border);
    background: rgba(11, 15, 23, 0.5);
  }
  .assistant-form textarea {
    flex: 1;
    min-width: 0;
    resize: none;
    max-height: 82px;
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--surface);
    color: var(--text);
    font: 500 12.5px/1.35 var(--font-sans);
    padding: 8px 9px;
    outline: none;
    user-select: text;
  }
  .assistant-form textarea:focus {
    border-color: var(--accent);
  }
  .assistant-send {
    border: 1px solid rgba(91, 155, 213, 0.55);
    background: rgba(91, 155, 213, 0.22);
    color: #e0f2fe;
    border-radius: 10px;
    padding: 8px 11px;
    font: 700 11.5px/1.2 var(--font-sans);
    cursor: pointer;
    flex-shrink: 0;
  }
  .assistant-send:hover:not(:disabled) {
    background: rgba(91, 155, 213, 0.34);
  }
  .assistant-send:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .assistant-foot {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 11px 8px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: 9.5px;
    line-height: 1.35;
  }
  .assistant-foot-meta {
    color: var(--subtle);
  }

  .assistant-fab.collapsed {
    width: 34px;
    height: 34px;
    padding: 0;
    justify-content: center;
    border-radius: 50%;
  }
  .assistant-collapse-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 50%;
    border: 1px solid rgba(148, 163, 184, 0.28);
    background: rgba(15, 23, 42, 0.62);
    color: #e2e8f0;
    font-size: 14px;
    line-height: 1;
    display: grid;
    place-items: center;
    cursor: pointer;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.45);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
  }
  .assistant-collapse-btn:hover {
    color: #fff;
    border-color: var(--accent);
  }
  @media (max-width: 700px) {
    .assistant-fab-wrap {
      right: 12px;
      left: auto;
      bottom: calc(192px + var(--safe-bottom));
    }
    .assistant-panel {
      left: 10px;
      right: 10px;
      width: auto;
      bottom: calc(164px + var(--safe-bottom));
      height: min(520px, calc(100dvh - 190px));
    }
  }
</style>
