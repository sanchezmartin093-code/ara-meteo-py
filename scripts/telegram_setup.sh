#!/usr/bin/env bash
# Configure the Ára Alert Telegram bot without printing the token.
#
# Usage:
#   read -s "TELEGRAM_BOT_TOKEN?Pegá el token y Enter: "; export TELEGRAM_BOT_TOKEN
#   bash scripts/telegram_setup.sh https://www.ara-alert.com
#
# Optional:
#   TELEGRAM_WEBHOOK_SECRET=...   (generated if unset; persist it in the server env)
#
# Requirements: curl, jq, openssl. The webhook URL must be public HTTPS.
set -euo pipefail

BASE_URL="https://www.ara-alert.com"
SHOW_UPDATES=0
for arg in "$@"; do
  case "$arg" in
    --updates) SHOW_UPDATES=1 ;;
    *) BASE_URL="$arg" ;;
  esac
done
: "${TELEGRAM_BOT_TOKEN:?Set TELEGRAM_BOT_TOKEN in the environment first}"
TOKEN="$TELEGRAM_BOT_TOKEN"
API="https://api.telegram.org/bot${TOKEN}"

if [ -z "${TELEGRAM_WEBHOOK_SECRET:-}" ]; then
  TELEGRAM_WEBHOOK_SECRET="$(openssl rand -hex 32)"
  echo "Generated TELEGRAM_WEBHOOK_SECRET=${TELEGRAM_WEBHOOK_SECRET}"
  echo "Add it to the server environment and restart before testing."
fi

echo "== getMe =="
curl -fsS "${API}/getMe" | jq '{ok, username: .result.username, id: .result.id}'

echo "== setWebhook =="
curl -fsS -X POST "${API}/setWebhook" \
  --data-urlencode "url=${BASE_URL%/}/api/telegram/webhook" \
  --data-urlencode "secret_token=${TELEGRAM_WEBHOOK_SECRET}" \
  --data-urlencode "drop_pending_updates=true" \
  --data-urlencode "allowed_updates=[\"message\",\"callback_query\"]" \
  | jq '{ok, description}'

echo "== setMyCommands =="
curl -fsS -X POST "${API}/setMyCommands" \
  --data-urlencode 'commands=[
    {"command":"start","description":"Configurar zona y preferencias"},
    {"command":"ahora","description":"Estado actual de mi zona"},
    {"command":"historial","description":"Últimos avisos recibidos"},
    {"command":"zona","description":"Cambiar departamento (ej. /zona CEN)"},
    {"command":"pausa","description":"Silencio temporal (ej. /pausa 24)"},
    {"command":"silencio","description":"Horario sin avisos (ej. /silencio 23 6)"},
    {"command":"estado","description":"Ver mi suscripción"},
    {"command":"compartir","description":"Compartir el mapa"},
    {"command":"stop","description":"Dar de baja los avisos"}
  ]' \
  | jq '{ok, description}'

echo "== getWebhookInfo =="
curl -fsS "${API}/getWebhookInfo" \
  | jq '{ok, url: .result.url, pending_update_count: .result.pending_update_count, last_error_message: .result.last_error_message}'

cat <<'EOF'

Next:
1. Add TELEGRAM_WEBHOOK_SECRET to the server environment and restart.
2. Send /start to the bot from your account, then run:
     bash scripts/telegram_setup.sh --updates
   to read your numeric chat id (use it as TELEGRAM_SHADOW_CHAT_ID).
3. Create the public channel, add the bot as administrator, and put the numeric
   channel id in TELEGRAM_CHANNELS.
4. Test from the server:
     ARA_ADMIN_TOKEN=... make notify-test
EOF

if [ "$SHOW_UPDATES" = "1" ]; then
  echo "== recent updates (chat ids) =="
  curl -fsS "${API}/getUpdates?limit=10" \
    | jq '.result[] | {chat_id: (.message.chat.id // .callback_query.message.chat.id), text: .message.text}'
fi
