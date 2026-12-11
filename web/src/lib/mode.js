// True for static Cloudflare Pages builds (demo data, no /api backend).
// The Rust server build leaves VITE_STATIC_MODE unset, so live data stays on.
export const STATIC_MODE = import.meta.env.VITE_STATIC_MODE === "true";
