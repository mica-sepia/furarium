#!/usr/bin/env bash
set -Eeuo pipefail

usage() {
  echo "Usage: sudo bash setup-nginx.sh <domain> <email>" >&2
  echo "Example: sudo bash setup-nginx.sh example.com admin@example.com" >&2
  exit 2
}

if [[ $# -ne 2 ]]; then
  usage
fi

DOMAIN=$1
EMAIL=$2
DOMAIN_RE='^([A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$'

if [[ ! $DOMAIN =~ $DOMAIN_RE ]]; then
  echo "Invalid domain: $DOMAIN" >&2
  exit 2
fi

if [[ ! $EMAIL =~ ^[^[:space:]@]+@[^[:space:]@]+\.[^[:space:]@]+$ ]]; then
  echo "Invalid email address: $EMAIL" >&2
  exit 2
fi

if [[ $EUID -ne 0 ]]; then
  echo "Run this script as root, for example: sudo bash setup-nginx.sh $DOMAIN $EMAIL" >&2
  exit 1
fi

if ! command -v apt-get >/dev/null 2>&1; then
  echo "This script supports Debian and Ubuntu servers with apt-get." >&2
  exit 1
fi

echo "Before continuing, point the domain's DNS to this server and allow inbound ports 80 and 6767."

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
WEB_ROOT=/var/www/furarium
AVAILABLE=/etc/nginx/sites-available/furarium
ENABLED=/etc/nginx/sites-enabled/furarium
CONFIG_MARKER="# Managed by the Furarium setup script."

for asset in index.html images.png; do
  if [[ ! -f "$SCRIPT_DIR/$asset" ]]; then
    echo "Required file not found: $SCRIPT_DIR/$asset" >&2
    exit 1
  fi
done

apt-get update
DEBIAN_FRONTEND=noninteractive apt-get install -y nginx certbot

mkdir -p /etc/nginx/sites-available /etc/nginx/sites-enabled

if [[ -e $AVAILABLE ]] && ! grep -Fqx "$CONFIG_MARKER" "$AVAILABLE"; then
  echo "Refusing to overwrite an existing Nginx config: $AVAILABLE" >&2
  exit 1
fi

if [[ -e $ENABLED || -L $ENABLED ]]; then
  if [[ "$(readlink -f "$ENABLED")" != "$AVAILABLE" ]]; then
    echo "Refusing to replace an existing Nginx site link: $ENABLED" >&2
    exit 1
  fi
else
  ln -s "$AVAILABLE" "$ENABLED"
fi

install -d -o root -g root -m 755 "$WEB_ROOT"
install -o root -g root -m 644 "$SCRIPT_DIR/index.html" "$WEB_ROOT/index.html"
install -o root -g root -m 644 "$SCRIPT_DIR/images.png" "$WEB_ROOT/images.png"

cat > "$AVAILABLE" <<EOF
$CONFIG_MARKER
server {
    listen 80;
    server_name $DOMAIN;
    root $WEB_ROOT;

    location ^~ /.well-known/acme-challenge/ {
        try_files \$uri =404;
    }

    location / {
        return 301 https://$DOMAIN:6767\$request_uri;
    }
}
EOF

write_https_config() {
  cat >> "$AVAILABLE" <<EOF
server {
    listen 6767 ssl;
    server_name $DOMAIN;
    root $WEB_ROOT;
    index index.html;
    ssl_certificate /etc/letsencrypt/live/$DOMAIN/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/$DOMAIN/privkey.pem;

    location / {
        try_files \$uri \$uri/ =404;
    }

    location ~ /\. {
        deny all;
    }
}
EOF
}

if [[ -f "/etc/letsencrypt/live/$DOMAIN/fullchain.pem" && -f "/etc/letsencrypt/live/$DOMAIN/privkey.pem" ]]; then
  write_https_config
fi

nginx -t
systemctl enable --now nginx
systemctl reload nginx

certbot certonly --webroot -w "$WEB_ROOT" --non-interactive --agree-tos \
  --email "$EMAIL" --cert-name "$DOMAIN" --keep-until-expiring \
  --deploy-hook "systemctl reload nginx" -d "$DOMAIN"

if ! grep -Fq 'listen 6767 ssl;' "$AVAILABLE"; then
  write_https_config
fi

nginx -t
systemctl reload nginx

if systemctl cat certbot.timer >/dev/null 2>&1; then
  systemctl enable --now certbot.timer
fi

echo "Furarium is configured for https://$DOMAIN:6767"
echo "Make sure DNS points $DOMAIN to this server and ports 80 and 6767 are allowed through its firewall."
