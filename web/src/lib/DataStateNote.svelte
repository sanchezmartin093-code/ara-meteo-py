<script>
  // Shared banner for empty, demo, unavailable and static data states.
  // A forecast slot must never look like a real zero: when there is no
  // product behind the numbers, the UI says so with this note instead.
  let {
    kind = "pending",
    title = "",
    detail = "",
    href = "",
    linkLabel = "",
  } = $props();

  const ICONS = {
    demo: "⚠",
    pending: "⏳",
    unavailable: "⛔",
    static: "🗄",
  };

  const DEFAULT_TITLE = {
    demo: "Datos de demostración",
    pending: "Información pendiente",
    unavailable: "Información no disponible",
    static: "Modo demo estático",
  };

  const DEFAULT_DETAIL = {
    demo: "No usar como pronóstico ni como aviso.",
    pending: "El servidor todavía no publicó este artefacto.",
    unavailable: "No se pudo obtener la información en este momento.",
    static: "Compilación sin backend: los valores no son operativos.",
  };

  const tone = $derived(
    ["demo", "pending", "unavailable", "static"].includes(kind) ? kind : "pending"
  );
  const icon = $derived(ICONS[tone]);
  const heading = $derived(title || DEFAULT_TITLE[tone]);
  const body = $derived(detail || DEFAULT_DETAIL[tone]);
</script>

<div class="data-state-note data-state-note--{tone}" role="note" aria-label={heading}>
  <span class="data-state-note__icon" aria-hidden="true">{icon}</span>
  <span class="data-state-note__body">
    <strong class="data-state-note__title">{heading}</strong>
    {#if body}
      <span class="data-state-note__detail">{body}</span>
    {/if}
    {#if href && linkLabel}
      <a class="data-state-note__link" {href}>{linkLabel}</a>
    {/if}
  </span>
</div>
