"""Recognize the encrypted boot screens before the session console exists."""

import sys


def classify(text: str) -> str:
    lower = " ".join(text.lower().replace("’", "'").split())
    if "emergency mode" in lower or "rdsosreport" in lower:
        return "emergency"
    if "unlock tilo" in lower or "disk passphrase or recovery" in lower:
        return "disk-prompt"
    if "incorrect password" in lower or "incorrect pin" in lower or "tries left" in lower \
            or "too many failed" in lower:
        return "signin-note"
    if "field empty" in lower or "can't sign in" in lower or "who's signing in" in lower \
            or "cant sign in" in lower:
        return "boot-signin"
    return "other"


def account_prompt(text: str, account: str, username: str) -> bool:
    """Only an empty password or PIN field for this installer fixture can take its secret."""
    lines = [" ".join(line.split()) for line in text.splitlines() if line.strip()]
    if classify(text) != "boot-signin" or account not in lines:
        return False
    # Small text sometimes drops out of OCR. If the username is legible
    # between the display name and field, it must be the installed one.
    after = lines[lines.index(account) + 1:]
    if after and after[0] == username:
        after = after[1:]
    return bool(after) and after[0] in ("Password", "PIN")


if __name__ == "__main__":
    if sys.argv[1:] == ["--classify"]:
        print(classify(sys.stdin.read()))
        sys.exit(0)
    sys.exit(0 if account_prompt(sys.stdin.read(), sys.argv[1], sys.argv[2]) else 1)
