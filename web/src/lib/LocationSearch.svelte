<script>
  import { PY_DEPARTMENTS } from "./departments.js";
  import { listPlaces, setActivePlace } from "./savedPlaces.js";

  let {
    searchExpanded = $bindable(false),
    searchQuery = $bindable(""),
    remoteHits = [],
    localSearchHits = [],
    onRunSearch = () => {},
    onJump = () => {},
    onClearRemote = () => {},
  } = $props();

  let searchInput = $state();
  let savedPlaces = $state([]);

  $effect(() => {
    if (searchExpanded) {
      savedPlaces = listPlaces();
      queueMicrotask(() => searchInput?.focus());
    }
  });

  function jumpSaved(place) {
    const dept = PY_DEPARTMENTS.find((d) => d.id === place.deptId);
    if (!dept) return;
    setActivePlace(place.id);
    onJump({ label: place.label, lon: dept.lon, lat: dept.lat });
  }

  function clearOrClose() {
    if (searchQuery) {
      searchQuery = "";
      onClearRemote();
    } else {
      searchExpanded = false;
    }
  }
</script>

{#if !searchExpanded}
  <button
    class="search-fab"
    onclick={() => (searchExpanded = true)}
    aria-label="Buscar ciudad o barrio"
    title="Buscar"
  >
    <svg
      viewBox="0 0 24 24"
      width="18"
      height="18"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      aria-hidden="true"
    >
      <circle cx="11" cy="11" r="7" />
      <line x1="16.5" y1="16.5" x2="21" y2="21" />
    </svg>
  </button>
{:else}
  <div
    class="top-search"
    role="search"
    aria-label="Buscar ciudad o barrio"
  >
    <div class="top-search-row">
      <svg
        viewBox="0 0 24 24"
        width="17"
        height="17"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <circle cx="11" cy="11" r="7" />
        <line x1="16.5" y1="16.5" x2="21" y2="21" />
      </svg>
      <input
        bind:this={searchInput}
        type="search"
        placeholder="Buscar ciudad o barrio…"
        bind:value={searchQuery}
        onkeydown={(e) => {
          if (e.key === "Enter") onRunSearch();
          if (e.key === "Escape") searchExpanded = false;
        }}
        aria-label="Buscar ciudad o barrio"
      />
      <button
        class="top-search-clear"
        type="button"
        onclick={clearOrClose}
        aria-label={searchQuery ? "Limpiar búsqueda" : "Cerrar búsqueda"}
      >
        ✕
      </button>
    </div>
    {#if !searchQuery && savedPlaces.length}
      <div class="top-search-hits">
        <small style="display:block;color:#94a3b8;padding:4px 8px 2px;">Tus lugares</small>
        {#each savedPlaces as place}
          <button class="search-hit" onclick={() => jumpSaved(place)}>
            ⭐ {place.label} · {PY_DEPARTMENTS.find((d) => d.id === place.deptId)?.name || place.deptId}
          </button>
        {/each}
      </div>
    {/if}
    {#if localSearchHits.length || remoteHits.length}
      <div class="top-search-hits">
        {#each localSearchHits as hit}
          <button class="search-hit" onclick={() => onJump(hit)}>📍 {hit.label}</button>
        {/each}
        {#each remoteHits as hit}
          <button class="search-hit remote" onclick={() => onJump(hit)}>🌐 {hit.label}</button>
        {/each}
      </div>
    {/if}
  </div>
{/if}
