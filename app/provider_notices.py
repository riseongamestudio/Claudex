"""Presentation identity for Cockpit-owned provider routing notices."""
import re

_SWITCH_ID = re.compile(r'msg_cockpit_switch_[0-9a-f]{32}\Z')


def is_account_switch_notice(item_id):
    return isinstance(item_id, str) and _SWITCH_ID.fullmatch(item_id) is not None
