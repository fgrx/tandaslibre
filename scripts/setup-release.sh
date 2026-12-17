#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
umask 077

if ! gh auth status --hostname github.com; then
    gh auth login --hostname github.com --web --git-protocol https
fi
permission=$(gh repo view fgrx/tandaslibre --json viewerPermission --jq .viewerPermission)
echo "Droits GitHub : $permission"
case "$permission" in
    WRITE|MAINTAIN|ADMIN) ;;
    *) echo "Droits d'écriture requis sur fgrx/tandaslibre." >&2; exit 1 ;;
esac

key="$HOME/.minisign/tandaslibre.key"
public="releases/tandaslibre.pub"
if [ -e "$key" ] || [ -e "$public" ]; then
    echo "Clé déjà présente. Vérifiez la paire existante avant de continuer." >&2
    exit 1
fi
mkdir -p "$HOME/.minisign" releases
minisign -G -E -s "$key" -p "$public"
chmod 644 "$public"
echo "Sauvegardez la clé privée chiffrée hors du dépôt : $key"
echo "Seule la clé publique doit être ajoutée à Git : $public"
