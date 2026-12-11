#!/usr/bin/env bash
set -Eeuo pipefail
umask 027

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CADDY_TEMPLATE="$SCRIPT_DIR/Caddyfile"
SERVICE_TEMPLATE="$SCRIPT_DIR/grpc-toolset.service"
APP_USER="grpc-toolset"
APP_DIR="${GRPC_TOOLSET_APP_DIR:-/opt/grpc-toolset}"
APP_PORT="${GRPC_TOOLSET_PORT:-1234}"
DOMAIN="${GRPC_TOOLSET_DOMAIN:-}"
EMAIL="${GRPC_TOOLSET_EMAIL:-}"
PUBLIC_URL="${GRPC_TOOLSET_PUBLIC_URL:-}"
ICP_NUMBER="${GRPC_TOOLSET_ICP_NUMBER:-}"
BINARY_PATH="${GRPC_TOOLSET_BINARY:-}"

TEMP_FILES=()
TIMESTAMP="$(date +%Y%m%d%H%M%S)"

log() {
    printf '[grpc-toolset] %s\n' "$*"
}

die() {
    printf '[grpc-toolset] ERROR: %s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Usage:
  sudo ./install.sh --domain example.com --email admin@example.com

The script must be run from the uploaded deploy directory. It installs Caddy,
finds the uploaded Linux ELF binary, installs the systemd service, validates the
Caddyfile, and starts both services.

Options:
  --domain DOMAIN       Public hostname served by Caddy.
  --email EMAIL         Email used for automatic HTTPS certificate notices.
  --public-url URL      Canonical HTTPS origin; defaults to https://DOMAIN.
  --binary PATH         Binary path, relative to this directory or absolute.
  --port PORT           Local application port; defaults to 1234.
  --app-dir PATH        Application directory; defaults to /opt/grpc-toolset.
  --icp-number VALUE    Optional GRPC_TOOLSET_ICP_NUMBER value.
  -h, --help            Show this help.

The same values can be supplied through GRPC_TOOLSET_DOMAIN,
GRPC_TOOLSET_EMAIL, GRPC_TOOLSET_PUBLIC_URL, GRPC_TOOLSET_BINARY,
GRPC_TOOLSET_PORT, GRPC_TOOLSET_APP_DIR, and GRPC_TOOLSET_ICP_NUMBER.
EOF
}

cleanup() {
    if ((${#TEMP_FILES[@]} > 0)); then
        rm -f -- "${TEMP_FILES[@]}"
    fi
}
trap cleanup EXIT

while (($# > 0)); do
    case "$1" in
        --domain)
            (($# >= 2)) || die "--domain requires a value"
            DOMAIN="$2"
            shift 2
            ;;
        --email)
            (($# >= 2)) || die "--email requires a value"
            EMAIL="$2"
            shift 2
            ;;
        --public-url)
            (($# >= 2)) || die "--public-url requires a value"
            PUBLIC_URL="$2"
            shift 2
            ;;
        --binary)
            (($# >= 2)) || die "--binary requires a value"
            BINARY_PATH="$2"
            shift 2
            ;;
        --port)
            (($# >= 2)) || die "--port requires a value"
            APP_PORT="$2"
            shift 2
            ;;
        --app-dir)
            (($# >= 2)) || die "--app-dir requires a value"
            APP_DIR="$2"
            shift 2
            ;;
        --icp-number)
            (($# >= 2)) || die "--icp-number requires a value"
            ICP_NUMBER="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            usage >&2
            die "unknown option: $1"
            ;;
    esac
done

if [[ $EUID -ne 0 ]]; then
    die "run this script as root, for example: sudo ./install.sh --domain example.com --email admin@example.com"
fi

if [[ ! -r /etc/os-release ]]; then
    die "cannot identify the operating system"
fi
# shellcheck disable=SC1091
source /etc/os-release
if [[ "${ID:-}" != "ubuntu" ]]; then
    die "this installer supports Ubuntu only (detected: ${ID:-unknown})"
fi

command -v apt-get >/dev/null 2>&1 || die "apt-get is required"
command -v systemctl >/dev/null 2>&1 || die "systemctl is required"

if [[ -z "$DOMAIN" && -t 0 ]]; then
    read -r -p "Public domain (for example grpc.example.com): " DOMAIN
fi
if [[ -z "$EMAIL" && -t 0 ]]; then
    read -r -p "Certificate notification email: " EMAIL
fi

[[ -n "$DOMAIN" ]] || die "a domain is required; use --domain or GRPC_TOOLSET_DOMAIN"
[[ -n "$EMAIL" ]] || die "an email is required; use --email or GRPC_TOOLSET_EMAIL"

if [[ ! "$DOMAIN" =~ ^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?(\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+$ ]]; then
    die "invalid public domain: $DOMAIN"
fi
if [[ ! "$EMAIL" =~ ^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}$ ]]; then
    die "invalid email address: $EMAIL"
fi

if [[ -z "$PUBLIC_URL" ]]; then
    PUBLIC_URL="https://$DOMAIN"
fi
PUBLIC_URL="${PUBLIC_URL%/}"
if [[ "$PUBLIC_URL" != https://* ]]; then
    die "--public-url must use HTTPS and contain only an origin"
fi
PUBLIC_HOST="${PUBLIC_URL#https://}"
if [[ -z "$PUBLIC_HOST" || "$PUBLIC_HOST" == */* || ! "$PUBLIC_HOST" =~ ^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?(\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+$ ]]; then
    die "invalid public URL: $PUBLIC_URL"
fi

if [[ ! "$APP_PORT" =~ ^[0-9]+$ ]] || ((APP_PORT < 1 || APP_PORT > 65535)); then
    die "invalid application port: $APP_PORT"
fi
if [[ "$APP_DIR" != /* || "$APP_DIR" == *[[:space:]]* ]]; then
    die "--app-dir must be an absolute path without whitespace"
fi
if [[ "$ICP_NUMBER" == *$'\n'* || "$ICP_NUMBER" == *$'\r'* || "$ICP_NUMBER" == *[[:space:]]* ]]; then
    die "--icp-number cannot contain whitespace or newlines"
fi

[[ -f "$CADDY_TEMPLATE" ]] || die "missing $CADDY_TEMPLATE"
[[ -f "$SERVICE_TEMPLATE" ]] || die "missing $SERVICE_TEMPLATE"

log "Installing required Ubuntu packages and Caddy"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y \
    apt-transport-https \
    ca-certificates \
    curl \
    debian-archive-keyring \
    debian-keyring \
    file \
    gnupg

install -d -m 0755 /usr/share/keyrings
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' \
    | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' \
    | tee /etc/apt/sources.list.d/caddy-stable.list >/dev/null
apt-get update
apt-get install -y caddy

if [[ -n "$BINARY_PATH" && "$BINARY_PATH" != /* ]]; then
    BINARY_PATH="$SCRIPT_DIR/$BINARY_PATH"
fi

if [[ -z "$BINARY_PATH" ]]; then
    DEFAULT_BINARY="$SCRIPT_DIR/grpc-toolset"
    if [[ -f "$DEFAULT_BINARY" ]]; then
        BINARY_PATH="$DEFAULT_BINARY"
    else
        CANDIDATES=()
        while IFS= read -r -d '' candidate; do
            binary_info="$(file -b -- "$candidate" 2>/dev/null || true)"
            if [[ "$binary_info" == ELF* && "$binary_info" == *executable* ]]; then
                CANDIDATES+=("$candidate")
            fi
        done < <(find "$SCRIPT_DIR" -maxdepth 1 -type f -print0)

        if ((${#CANDIDATES[@]} == 1)); then
            BINARY_PATH="${CANDIDATES[0]}"
        elif ((${#CANDIDATES[@]} == 0)); then
            die "no Linux ELF executable found in $SCRIPT_DIR; upload the release binary or use --binary PATH"
        else
            printf '%s\n' "[grpc-toolset] Multiple ELF executables found:" >&2
            printf '  %s\n' "${CANDIDATES[@]}" >&2
            die "use --binary PATH to select the release binary"
        fi
    fi
fi

[[ -f "$BINARY_PATH" ]] || die "binary not found: $BINARY_PATH"
BINARY_INFO="$(file -b -- "$BINARY_PATH")"
[[ "$BINARY_INFO" == ELF* && "$BINARY_INFO" == *executable* ]] || die "not a Linux ELF executable: $BINARY_PATH ($BINARY_INFO)"
log "Using binary: $BINARY_PATH"

if ! getent group "$APP_USER" >/dev/null 2>&1; then
    groupadd --system "$APP_USER"
fi
if ! id -u "$APP_USER" >/dev/null 2>&1; then
    useradd --system \
        --home-dir "$APP_DIR" \
        --shell /usr/sbin/nologin \
        --gid "$APP_USER" \
        "$APP_USER"
fi
install -d -o "$APP_USER" -g "$APP_USER" -m 0755 "$APP_DIR"

if [[ -f "$APP_DIR/grpc-toolset" ]]; then
    cp -a -- "$APP_DIR/grpc-toolset" "$APP_DIR/grpc-toolset.previous"
fi
install -o "$APP_USER" -g "$APP_USER" -m 0755 "$BINARY_PATH" "$APP_DIR/grpc-toolset.new"
mv -f -- "$APP_DIR/grpc-toolset.new" "$APP_DIR/grpc-toolset"

CADDY_RENDERED="$(mktemp)"
SERVICE_RENDERED="$(mktemp)"
TEMP_FILES+=("$CADDY_RENDERED" "$SERVICE_RENDERED")

awk -v domain="$DOMAIN" -v email="$EMAIL" -v port="$APP_PORT" '
    /^[[:space:]]*email[[:space:]]+/ {
        print "    email " email
        found_email = 1
        next
    }
    !found_site && $0 ~ /^[^[:space:]{}][^{}]*[[:space:]][{][[:space:]]*$/ {
        print domain " {"
        found_site = 1
        next
    }
    {
        gsub(/127[.]0[.]0[.]1(:[0-9]+)?/, "127.0.0.1:" port)
        print
    }
    END {
        if (!found_email || !found_site) exit 1
    }
' "$CADDY_TEMPLATE" > "$CADDY_RENDERED" || die "could not render Caddyfile from $CADDY_TEMPLATE"

awk \
    -v app_user="$APP_USER" \
    -v app_dir="$APP_DIR" \
    -v port="$APP_PORT" \
    -v public_url="$PUBLIC_URL" \
    -v icp_number="$ICP_NUMBER" '
    /^[[:space:]]*User=/ {
        print "User=" app_user
        found_user = 1
        next
    }
    /^[[:space:]]*Group=/ {
        print "Group=" app_user
        found_group = 1
        next
    }
    /^[[:space:]]*WorkingDirectory=/ {
        print "WorkingDirectory=" app_dir
        found_working_directory = 1
        next
    }
    /^[[:space:]]*ExecStart=/ {
        print "ExecStart=" app_dir "/grpc-toolset"
        found_exec_start = 1
        next
    }
    /^[[:space:]]*Environment=HOST=/ {
        print "Environment=HOST=127.0.0.1"
        found_host = 1
        next
    }
    /^[[:space:]]*Environment=PORT=/ {
        print "Environment=PORT=" port
        found_port = 1
        next
    }
    /^[[:space:]]*Environment=GRPC_TOOLSET_PUBLIC_URL=/ {
        print "Environment=GRPC_TOOLSET_PUBLIC_URL=" public_url
        found_public_url = 1
        next
    }
    /^[[:space:]]*#?[[:space:]]*Environment=GRPC_TOOLSET_ICP_NUMBER=/ {
        if (icp_number != "") print "Environment=GRPC_TOOLSET_ICP_NUMBER=" icp_number
        else print "# Environment=GRPC_TOOLSET_ICP_NUMBER=replace-with-real-number"
        found_icp = 1
        next
    }
    /^\[Install\]/ && icp_number != "" && !found_icp {
        print "Environment=GRPC_TOOLSET_ICP_NUMBER=" icp_number
    }
    { print }
    END {
        if (!found_user || !found_group || !found_working_directory || !found_exec_start || !found_host || !found_port || !found_public_url) exit 1
    }
' "$SERVICE_TEMPLATE" > "$SERVICE_RENDERED" || die "could not render systemd service from $SERVICE_TEMPLATE"

backup_file() {
    local destination="$1"
    if [[ -e "$destination" ]]; then
        cp -a -- "$destination" "$destination.bak.$TIMESTAMP"
        log "Backed up $destination to $destination.bak.$TIMESTAMP"
    fi
}

log "Installing systemd service"
backup_file /etc/systemd/system/grpc-toolset.service
install -o root -g root -m 0644 "$SERVICE_RENDERED" /etc/systemd/system/grpc-toolset.service
systemctl daemon-reload
systemctl enable grpc-toolset
systemctl restart grpc-toolset

log "Waiting for grpc-toolset on 127.0.0.1:$APP_PORT"
for _ in {1..20}; do
    if curl --fail --silent --show-error --max-time 5 "http://127.0.0.1:$APP_PORT/healthz" >/dev/null; then
        break
    fi
    sleep 1
done
if ! curl --fail --silent --show-error --max-time 5 "http://127.0.0.1:$APP_PORT/healthz" >/dev/null; then
    journalctl -u grpc-toolset -n 50 --no-pager >&2 || true
    die "grpc-toolset did not become ready on 127.0.0.1:$APP_PORT"
fi

log "Validating and installing Caddy configuration"
caddy validate --config "$CADDY_RENDERED" --adapter caddyfile
install -d -o root -g root -m 0755 /etc/caddy
backup_file /etc/caddy/Caddyfile
install -o root -g root -m 0644 "$CADDY_RENDERED" /etc/caddy/Caddyfile
caddy fmt --overwrite /etc/caddy/Caddyfile
caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile

if systemctl is-active --quiet caddy; then
    systemctl reload caddy
else
    systemctl enable --now caddy
fi
systemctl is-active --quiet caddy || die "caddy is not active after configuration"

log "Deployment complete"
printf '  Domain:       %s\n' "$DOMAIN"
printf '  Public URL:   %s\n' "$PUBLIC_URL"
printf '  App endpoint: http://127.0.0.1:%s\n' "$APP_PORT"
printf '  Binary:       %s\n' "$APP_DIR/grpc-toolset"
printf '\nNext checks:\n'
printf '  curl --fail --silent --show-error https://%s/ >/dev/null\n' "$DOMAIN"
printf '  curl --fail --silent --show-error https://%s/sitemap.xml >/dev/null\n' "$DOMAIN"
