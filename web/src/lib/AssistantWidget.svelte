<script>
  import { onDestroy, onMount, tick } from "svelte";

  let {
    pickedPoint = null,
    activeSavedDept = null,
    activeHour = 0,
    layer = "threat",
    open = $bindable(false),
  } = $props();

  const STORAGE_KEY = "ara_assistant_session_v1";
  const DETAIL_KEY = "ara_assistant_detail_v1";
  const LANG_KEY = "ara_assistant_lang_v1";

  const T_ES = {
    fab: "Asistente",
    title: "Asistente Ára Alert",
    subtitle: "FAQ + punto/hora activo · experimental",
    context: "Contexto",
    welcome:
      "Hola. Puedo explicarte cómo funciona Ára Alert e interpretar el punto y la hora seleccionados. Soy experimental y no soy un servicio oficial de la DMH-DINAC.",
    placeholder: "Preguntá en español, guaraní o English…",
    send: "Enviar",
    clear: "Borrar",
    close: "Cerrar",
    typing: "Pensando…",
    loading: "Cargando historial…",
    fallback: "FAQ local",
    guardrail: "Protegido",
    ai: "IA",
    footer:
      "NO OFICIAL DMH-DINAC · Respuestas experimentales; verificá /faq/ y los avisos oficiales.",
    retention: "Conversación guardada 30 días. Podés borrarla cuando quieras.",
    clearConfirm: "¿Borrar la conversación?",
    error: "No se pudo obtener respuesta. Reintentá.",
    errorHistory: "No se pudo cargar el historial de la conversación.",
    prompts: [
      "¿Me tengo que preocupar?",
      "¿Va a llover fuerte?",
      "¿Qué hago ahora?",
      "¿Es un aviso oficial?",
    ],
    speak: "Escuchar",
    stopSpeaking: "Detener lectura",
    semaforo: "Semáforo",
    semaforoVerde: "Verde",
    semaforoAmarillo: "Amarillo",
    semaforoNaranja: "Naranja",
    semaforoRojo: "Rojo",
    feedbackQuestion: "¿Se entendió?",
    feedbackYes: "Sí",
    feedbackNo: "No",
    feedbackThanks: "¡Gracias! Lo vamos a revisar.",
    feedbackReasonPrompt: "¿Qué parte no quedó clara?",
    feedbackReasons: [
      { value: "confusing", label: "Confusa" },
      { value: "too_technical", label: "Muy técnica" },
      { value: "missing_info", label: "Falta información" },
      { value: "incorrect", label: "Incorrecta" },
      { value: "other", label: "Otra" },
    ],
    feedbackSendError: "No se pudo enviar la valoración.",
    detail: "Detalle",
    detailSimple: "Simple",
    detailTechnical: "Técnico",
    languageTitle: "Idioma (guaraní piloto, revisión nativa pendiente)",
  };

  const T_EN = {
    fab: "Assistant",
    title: "Ára Alert Assistant",
    subtitle: "FAQ + active point/hour · experimental",
    context: "Context",
    welcome:
      "Hi. I can explain how Ára Alert works and interpret the selected point/hour. I am experimental and not an official DMH-DINAC service.",
    placeholder: "Ask in English, español or guaraní…",
    send: "Send",
    clear: "Clear",
    close: "Close",
    typing: "Thinking…",
    loading: "Loading history…",
    fallback: "Local FAQ",
    guardrail: "Guardrail",
    ai: "AI",
    footer:
      "NOT OFFICIAL DMH-DINAC · Experimental answers; check /faq/ and official warnings.",
    retention: "Conversation stored for 30 days. You can clear it at any time.",
    clearConfirm: "Clear the conversation?",
    error: "Could not get a reply. Please try again.",
    errorHistory: "Could not load the conversation history.",
    prompts: [
      "Should I worry?",
      "Will it rain hard?",
      "What should I do now?",
      "Is this an official warning?",
    ],
    speak: "Listen",
    stopSpeaking: "Stop reading",
    semaforo: "Traffic light",
    semaforoVerde: "Green",
    semaforoAmarillo: "Yellow",
    semaforoNaranja: "Orange",
    semaforoRojo: "Red",
    feedbackQuestion: "Was it clear?",
    feedbackYes: "Yes",
    feedbackNo: "No",
    feedbackThanks: "Thanks! We will review it.",
    feedbackReasonPrompt: "What part was not clear?",
    feedbackReasons: [
      { value: "confusing", label: "Confusing" },
      { value: "too_technical", label: "Too technical" },
      { value: "missing_info", label: "Missing information" },
      { value: "incorrect", label: "Incorrect" },
      { value: "other", label: "Other" },
    ],
    feedbackSendError: "Could not send your feedback.",
    detail: "Detail",
    detailSimple: "Simple",
    detailTechnical: "Technical",
    languageTitle: "Language (Guaraní pilot, native review pending)",
  };

  const T_GN = {
    fab: "Pytyvõhára",
    title: "Ára Alert Pytyvõhára",
    subtitle: "FAQ + tenda/ára · experimental",
    context: "Contexto",
    welcome:
      "Mba'éichapa. Aipytyvõkuaa ndéve Ára Alert rehe ha amombe'úkuaa pe tenda ha ára reiporavóva. Che niko experimental, ndaha'éi DMH-DINAC marandu oficial.",
    placeholder: "Eporandu español, guaraní térã English…",
    send: "Mondo",
    clear: "Mopotĩ",
    close: "Mboty",
    typing: "Aipensa…",
    loading: "Aheka rembiasa…",
    fallback: "FAQ local",
    guardrail: "Protegido",
    ai: "IA",
    footer:
      "NDAHA'ÉI DMH-DINAC OFICIAL · Ñe'ẽ experimental; ehecha /faq/ ha marandu oficial.",
    retention: "Ñe'ẽ ñongatupy 30 ára. Ikatu remopotĩ araka'eve.",
    clearConfirm: "¿Remopotĩ pe ñe'ẽ?",
    error: "Ndajapokuaái respuesta. Eha'ã jey.",
    errorHistory: "Ndajapokuaái rembiasa.",
    prompts: [
      "¿Ajekyhyje rangue?",
      "¿Oúta ama vai?",
      "¿Mba'épa ajapo ko'ága?",
      "¿Marandu oficial piko?",
    ],
    speak: "Ñe'ẽ",
    stopSpeaking: "Mboty ñe'ẽ",
    semaforo: "Semáforo",
    semaforoVerde: "Verde",
    semaforoAmarillo: "Amarillo",
    semaforoNaranja: "Naranja",
    semaforoRojo: "Rojo",
    feedbackQuestion: "¿Reentendépa?",
    feedbackYes: "Héi",
    feedbackNo: "Nahániri",
    feedbackThanks: "Aguyje! Jahecháta jey.",
    feedbackReasonPrompt: "¿Mba'épa ndojeentendéi porã?",
    feedbackReasons: [
      { value: "confusing", label: "Ndojekuaái porã" },
      { value: "too_technical", label: "Hetáite técnico" },
      { value: "missing_info", label: "Ndaipóri marandu" },
      { value: "incorrect", label: "Ndoikói" },
      { value: "other", label: "Ambue" },
    ],
    feedbackSendError: "Ndajapokuaái romondo.",
    detail: "Detalle",
    detailSimple: "Simple",
    detailTechnical: "Técnico",
    languageTitle: "Idioma (guaraní piloto, revisión nativa pendiente)",
  };

  function initialLang() {
    try {
      const saved = localStorage.getItem(LANG_KEY);
      if (saved === "es" || saved === "gn" || saved === "en") return saved;
    } catch {
      /* private mode */
    }
    const nav = typeof navigator !== "undefined" ? String(navigator.language || "").toLowerCase() : "";
    if (nav.startsWith("gn")) return "gn";
    if (nav.startsWith("en")) return "en";
    return "es";
  }

  function initialDetail() {
    try {
      return localStorage.getItem(DETAIL_KEY) === "technical" ? "technical" : "simple";
    } catch {
      return "simple";
    }
  }

  let lang = $state(initialLang());
  const T = $derived(lang === "en" ? T_EN : lang === "gn" ? T_GN : T_ES);

  let sessionId = $state("");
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
  let viewportHeight = $state(0);
  let viewportBottom = $state(0);
  let detailMode = $state(initialDetail());
  let speakingIdx = $state(-1);
  let speechAvailable =
    typeof window !== "undefined" && "speechSynthesis" in window && "SpeechSynthesisUtterance" in window;
  let feedbackChoice = $state("");
  let feedbackSent = $state(false);
  let feedbackSending = $state(false);
  let feedbackError = $state("");
  const latestAssistantIndex = $derived.by(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i]?.role === "assistant") return i;
    }
    return -1;
  });

  const LAYER_NAMES = $derived.by(() => {
    if (lang === "en") {
      return {
        threat: "Combined threat",
        rain: "Rain",
        storm: "Storms",
        wind_gust: "Wind",
        hail_proxy: "Hail",
        flash_flood: "Raudal",
      };
    }
    if (lang === "gn") {
      return {
        threat: "Mba'e vai",
        rain: "Ama",
        storm: "Ara vai",
        wind_gust: "Yvytu",
        hail_proxy: "Amandau",
        flash_flood: "Raudal",
      };
    }
    return {
      threat: "Amenaza",
      rain: "Lluvia",
      storm: "Tormentas",
      wind_gust: "Viento",
      hail_proxy: "Granizo",
      flash_flood: "Raudal",
    };
  });

  function cycleLanguage() {
    const order = ["es", "gn", "en"];
    lang = order[(order.indexOf(lang) + 1) % order.length];
    try {
      localStorage.setItem(LANG_KEY, lang);
    } catch {
      /* private mode */
    }
    stopSpeech();
  }

  function toggleDetail() {
    detailMode = detailMode === "technical" ? "simple" : "technical";
    try {
      localStorage.setItem(DETAIL_KEY, detailMode);
    } catch {
      /* private mode */
    }
  }

  function semaforoLabel(value) {
    if (value === "verde") return T.semaforoVerde;
    if (value === "amarillo") return T.semaforoAmarillo;
    if (value === "naranja") return T.semaforoNaranja;
    if (value === "rojo") return T.semaforoRojo;
    return "";
  }

  function stopSpeech() {
    if (speechAvailable && typeof window !== "undefined") {
      try {
        window.speechSynthesis.cancel();
      } catch {
        /* ignore */
      }
    }
    speakingIdx = -1;
  }

  function speakMessage(text, idx) {
    if (!speechAvailable || !text) return;
    if (speakingIdx === idx) {
      stopSpeech();
      return;
    }
    try {
      window.speechSynthesis.cancel();
      const utterance = new window.SpeechSynthesisUtterance(String(text));
      utterance.lang = lang === "en" ? "en-US" : "es-PY";
      utterance.rate = 0.95;
      utterance.onend = () => {
        if (speakingIdx === idx) speakingIdx = -1;
      };
      utterance.onerror = () => {
        if (speakingIdx === idx) speakingIdx = -1;
      };
      speakingIdx = idx;
      window.speechSynthesis.speak(utterance);
    } catch {
      speakingIdx = -1;
    }
  }

  async function sendFeedback(rating, reason) {
    if (feedbackSending || !sessionId) return;
    feedbackSending = true;
    feedbackError = "";
    if (rating === "down") feedbackChoice = "down";
    try {
      const res = await fetch("/api/assistant/feedback", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          session_id: sessionId,
          rating,
          reason,
        }),
      });
      if (!res.ok) throw new Error("feedback");
      feedbackSent = true;
    } catch {
      feedbackError = T.feedbackSendError;
    } finally {
      feedbackSending = false;
    }
  }

  function syncAssistantViewport() {
    if (typeof window === "undefined") return;
    const vv = window.visualViewport;
    const layoutHeight = Math.max(
      document.documentElement?.clientHeight || 0,
      window.innerHeight || 0
    );
    const height = vv?.height || window.innerHeight || 0;
    const top = vv?.offsetTop || 0;
    viewportHeight = Math.round(height);
    viewportBottom = Math.round(Math.max(0, layoutHeight - (top + height)));
  }

  const assistantPanelStyle = $derived.by(() => {
    if (!viewportHeight) return "";
    const height = Math.max(
      220,
      Math.min(Math.round(viewportHeight * 0.78), Math.max(220, viewportHeight - 64))
    );
    return `--assistant-height:${height}px;--assistant-bottom:${viewportBottom}px;`;
  });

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
    syncAssistantViewport();
    window.addEventListener("resize", syncAssistantViewport);
    window.visualViewport?.addEventListener("resize", syncAssistantViewport);
    window.visualViewport?.addEventListener("scroll", syncAssistantViewport);
  });

  onDestroy(() => {
    if (typeof window === "undefined") return;
    window.removeEventListener("resize", syncAssistantViewport);
    window.visualViewport?.removeEventListener("resize", syncAssistantViewport);
    window.visualViewport?.removeEventListener("scroll", syncAssistantViewport);
    stopSpeech();
  });

  // The trigger button lives in the unified map action rail; react to `open`
  // changes from the parent (focus input, load status and history on first open).
  let wasOpen = false;
  $effect(() => {
    const isOpen = open;
    if (isOpen && !wasOpen) {
      wasOpen = true;
      void (async () => {
        syncAssistantViewport();
        await tick();
        inputEl?.focus();
        void loadStatus();
        if (!historyLoaded && !loadingHistory) void loadHistory();
      })();
    } else if (!isOpen) {
      wasOpen = false;
    }
  });

  const activePlace = $derived.by(() => {
    if (pickedPoint && Number.isFinite(Number(pickedPoint.lon)) && Number.isFinite(Number(pickedPoint.lat))) {
      return {
        lon: Number(pickedPoint.lon),
        lat: Number(pickedPoint.lat),
        label:
          pickedPoint.label ||
          (lang === "en" ? "Selected point" : lang === "gn" ? "Tenda poravopyre" : "Punto seleccionado"),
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
  function contextLabelText() {
    return `${activePlace.label} · +${activeHour} h · ${LAYER_NAMES[layer] || layer}`;
  }
  const contextLabel = $derived(contextLabelText());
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
            semaforo: null,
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

  function closePanel() {
    stopSpeech();
    open = false;
  }

  async function clearConversation() {
    if (sending) return;
    stopSpeech();
    feedbackChoice = "";
    feedbackSent = false;
    feedbackError = "";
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
    stopSpeech();
    feedbackChoice = "";
    feedbackSent = false;
    feedbackError = "";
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
          locale: lang,
          detail: detailMode,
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
            (lang === "en"
              ? "Too many requests. Please wait a moment and try again."
              : lang === "gn"
                ? "Hetáma jerure. Eha'ã jey sapy'ami."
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
          semaforo: data.easy_read?.resumen_general?.semaforo || null,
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
      return d.toLocaleTimeString(lang === "en" ? "en-US" : "es-PY", {
        hour: "2-digit",
        minute: "2-digit",
        timeZone: "America/Asuncion",
      });
    } catch {
      return "";
    }
  }
</script>

{#if open}
  <div class="assistant-panel" style={assistantPanelStyle} role="dialog" aria-modal="false" aria-label={T.title}>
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
      <button
        type="button"
        class="assistant-chip-btn"
        onclick={cycleLanguage}
        title={T.languageTitle}
        aria-label={T.languageTitle}
      >
        {lang.toUpperCase()}
      </button>
      <button
        type="button"
        class="assistant-chip-btn"
        class:active={detailMode === "technical"}
        onclick={toggleDetail}
        title={T.detail}
        aria-label={T.detail}
      >
        {detailMode === "technical" ? T.detailTechnical : T.detailSimple}
      </button>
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
        <div
          class="assistant-msg semaforo-{msg.semaforo || 'none'}"
          class:user={msg.role === "user"}
        >
          <div class="assistant-bubble">
            <span class="assistant-msg-text">{msg.content}</span>
          </div>
          <div class="assistant-msg-meta">
            {#if msg.role === "assistant"}
              <span class:fallback={msg.source === "faq_fallback" || msg.source === "guardrail"} class="assistant-source">
                {msg.source === "guardrail" ? T.guardrail : msg.source === "faq_fallback" ? T.fallback : T.ai}
              </span>
              {#if msg.semaforo}
                <span class="assistant-semaforo semaforo-{msg.semaforo}" title={T.semaforo}>
                  <i aria-hidden="true"></i>{semaforoLabel(msg.semaforo)}
                </span>
              {/if}
              {#if speechAvailable}
                <button
                  type="button"
                  class="assistant-mini-btn"
                  onclick={() => speakMessage(msg.content, idx)}
                  aria-label={speakingIdx === idx ? T.stopSpeaking : T.speak}
                  title={speakingIdx === idx ? T.stopSpeaking : T.speak}
                >
                  {speakingIdx === idx ? "⏹" : "🔊"}
                </button>
              {/if}
            {/if}
            {#if timeLabel(msg.created_utc)}
              <span>{timeLabel(msg.created_utc)} PY</span>
            {/if}
          </div>
          {#if msg.role === "assistant" && idx === latestAssistantIndex && !sending}
            <div class="assistant-feedback">
              {#if feedbackSent}
                <span class="assistant-feedback-thanks">{T.feedbackThanks}</span>
              {:else if !feedbackChoice}
                <span>{T.feedbackQuestion}</span>
                <button
                  type="button"
                  class="assistant-feedback-btn"
                  disabled={feedbackSending}
                  onclick={() => sendFeedback("up", "helpful")}
                >
                  👍 {T.feedbackYes}
                </button>
                <button
                  type="button"
                  class="assistant-feedback-btn"
                  disabled={feedbackSending}
                  onclick={() => {
                    feedbackChoice = "down";
                    feedbackError = "";
                  }}
                >
                  👎 {T.feedbackNo}
                </button>
              {:else if feedbackChoice === "down"}
                <span>{T.feedbackReasonPrompt}</span>
                <div class="assistant-feedback-reasons">
                  {#each T.feedbackReasons as reason}
                    <button
                      type="button"
                      class="assistant-feedback-btn"
                      disabled={feedbackSending}
                      onclick={() => sendFeedback("down", reason.value)}
                    >
                      {reason.label}
                    </button>
                  {/each}
                </div>
              {/if}
              {#if feedbackError}
                <span class="assistant-feedback-error" role="alert">{feedbackError}</span>
              {/if}
            </div>
          {/if}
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
        onfocus={() => void scrollToBottom()}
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
  </div>
{/if}

<style>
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
    flex: 1;
  }
  .assistant-chip-btn {
    flex-shrink: 0;
    border: 1px solid var(--border);
    background: var(--surface-elevated);
    color: var(--muted);
    border-radius: 999px;
    padding: 2px 7px;
    font: 700 9.5px/1.3 var(--font-sans);
    cursor: pointer;
    white-space: nowrap;
  }
  .assistant-chip-btn:hover {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .assistant-chip-btn.active {
    color: #fde68a;
    border-color: rgba(245, 158, 11, 0.55);
    background: rgba(245, 158, 11, 0.14);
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
  .assistant-semaforo {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border-radius: 999px;
    font-weight: 700;
    background: rgba(148, 163, 184, 0.14);
    color: #e2e8f0;
  }
  .assistant-semaforo i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #94a3b8;
    flex-shrink: 0;
  }
  .assistant-semaforo.semaforo-verde i { background: #22c55e; box-shadow: 0 0 6px rgba(34, 197, 94, 0.7); }
  .assistant-semaforo.semaforo-amarillo i { background: #eab308; box-shadow: 0 0 6px rgba(234, 179, 8, 0.7); }
  .assistant-semaforo.semaforo-naranja i { background: #f97316; box-shadow: 0 0 6px rgba(249, 115, 22, 0.75); }
  .assistant-semaforo.semaforo-rojo i { background: #ef4444; box-shadow: 0 0 6px rgba(239, 68, 68, 0.8); }
  .assistant-msg.semaforo-verde .assistant-bubble { border-left: 3px solid #22c55e; }
  .assistant-msg.semaforo-amarillo .assistant-bubble { border-left: 3px solid #eab308; }
  .assistant-msg.semaforo-naranja .assistant-bubble { border-left: 3px solid #f97316; }
  .assistant-msg.semaforo-rojo .assistant-bubble { border-left: 3px solid #ef4444; }
  .assistant-mini-btn {
    border: 1px solid var(--border);
    background: transparent;
    color: var(--muted);
    border-radius: 6px;
    padding: 1px 5px;
    font-size: 10px;
    line-height: 1.25;
    cursor: pointer;
  }
  .assistant-mini-btn:hover {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .assistant-feedback {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    padding: 2px 2px 0;
    color: var(--muted);
    font-size: 10px;
    line-height: 1.35;
  }
  .assistant-feedback-reasons {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    width: 100%;
  }
  .assistant-feedback-btn {
    border: 1px solid var(--border);
    background: rgba(30, 41, 59, 0.55);
    color: #e2e8f0;
    border-radius: 999px;
    padding: 2px 8px;
    font: 600 10px/1.3 var(--font-sans);
    cursor: pointer;
  }
  .assistant-feedback-btn:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .assistant-feedback-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .assistant-feedback-thanks {
    color: #86efac;
    font-weight: 600;
  }
  .assistant-feedback-error {
    color: #fca5a5;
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

  @media (max-width: 700px) {
    .assistant-panel {
      left: 8px;
      right: 8px;
      width: auto;
      bottom: calc(var(--assistant-bottom, 0px) + 8px + var(--safe-bottom));
      height: var(--assistant-height, min(78dvh, calc(100dvh - 96px)));
      max-height: calc(100dvh - 72px);
      border-radius: 18px;
    }
  }
</style>
