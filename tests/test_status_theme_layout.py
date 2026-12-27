from __future__ import annotations

import re
from pathlib import Path


LAYOUT_CSS = Path("theme/layout.css")


def _normalized_css() -> str:
    text = re.sub(r"/\*.*?\*/", "", LAYOUT_CSS.read_text(encoding="utf-8"), flags=re.S)
    return re.sub(r"\s+", " ", text).strip()


def test_layout_css_preserves_empty_status_spacer() -> None:
    css = _normalized_css()
    assert (
        ".basicappdetailssectionstyler_AppDetailsRoot_3fp5y "
        "> .basicappdetailssectionstyler_PlaySection_3scbH "
        "+ .Panel:empty { height: 30px !important; }"
    ) in css


def test_layout_css_extends_clean_gameview_hero_behind_all_status_rows() -> None:
    css = _normalized_css()
    expected = (
        ".appdetails_InnerContainer_1Svpj:has("
        " .basicappdetailssectionstyler_AppDetailsRoot_3fp5y"
        " > .basicappdetailssectionstyler_PlaySection_3scbH"
        " + :is("
        " .Panel:empty,"
        " .appdetailsplaysection_CloudStatusRow_QvHky,"
        ' [data-sdh-ludusavi-status-row="true"]'
        " )"
        " ) :is("
        " .sharedappdetailsheader_HeaderBackgroundImage_1sarA,"
        " .sharedappdetailsheader_ImgSrc__dije"
        " ) { min-height: calc(var(--CGV-image-height, 0px) + 30px) !important; }"
    )
    compact = re.sub(r"\s+", "", css)
    expected_compact = re.sub(r"\s+", "", expected)
    assert expected_compact in compact
