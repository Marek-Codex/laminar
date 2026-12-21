#pragma once

#include <QAbstractItemView>
#include <QApplication>
#include <QColor>
#include <QComboBox>
#include <QFormLayout>
#include <QPalette>
#include <QSizePolicy>
#include <QString>

namespace PlexusUi {

struct Tokens {
    bool dark = true;
    QColor surface, card, sunken, hover, line, lineStrong;
    QColor text, muted, faint;
    QColor accent, onAccent;
    QColor ok, warn, err;
};

inline QColor mix(const QColor &a, const QColor &b, qreal t)
{
    const qreal u = 1.0 - t;
    return QColor::fromRgbF(
        a.redF() * u + b.redF() * t,
        a.greenF() * u + b.greenF() * t,
        a.blueF() * u + b.blueF() * t);
}

inline QString css(const QColor &c) { return c.name(QColor::HexRgb); }

inline QString rgba(const QColor &c, int alpha)
{
    return QString("rgba(%1,%2,%3,%4)").arg(c.red()).arg(c.green()).arg(c.blue()).arg(alpha);
}

inline Tokens tokens()
{
    const QPalette p = qApp ? qApp->palette() : QPalette();
    const QColor window = p.color(QPalette::Window);
    const QColor text = p.color(QPalette::WindowText);
    const qsizetype ss_len = qApp ? qApp->styleSheet().size() : -1;

    static bool has_cache = false;
    static qsizetype cached_ss_len = -2;
    static QRgb cached_win = 0;
    static QRgb cached_txt = 0;
    static Tokens cached;

    if (has_cache && ss_len == cached_ss_len && window.rgba() == cached_win && text.rgba() == cached_txt) {
        return cached;
    }

    bool qss_dark = false;
    if (qApp) {
        const QString ss = qApp->styleSheet().toLower();
        if (ss.contains("#272a33") || ss.contains("#1d1f26") || ss.contains("#1f1e1f") ||
            ss.contains("#2b2e38") || ss.contains("#23262e") || ss.contains("#2e2f37")) {
            qss_dark = true;
        }
    }

    Tokens t;
    t.dark = qss_dark || (window.lightness() < 128) || (text.lightness() > window.lightness());

    if (t.dark) {
        if (window.lightness() >= 128) {
            t.surface = QColor("#272A33");
            t.card = QColor("#303440");
            t.sunken = QColor("#1D1F26");
            t.hover = QColor("#3C404D");
            t.line = QColor("#464B59");
            t.lineStrong = QColor("#5B6273");
            t.text = QColor("#FFFFFF");
            t.muted = QColor("#B4B4B4");
            t.faint = QColor("#7F8699");
        } else {
            t.surface = window;
            t.card = mix(window, text, 0.06);
            t.sunken = mix(window, QColor(0, 0, 0), 0.24);
            t.hover = mix(window, text, 0.12);
            t.line = mix(window, text, 0.18);
            t.lineStrong = mix(window, text, 0.34);
            t.text = text;
            t.muted = mix(text, window, 0.32);
            t.faint = mix(text, window, 0.54);
        }
        t.accent = QColor("#3CA0FF");
        t.onAccent = QColor("#0C2745");
        t.ok = QColor("#47D7B2");
        t.warn = QColor("#E9A93F");
        t.err = QColor("#F06B6B");
    } else {
        t.surface = window;
        t.card = mix(window, text, 0.03);
        t.sunken = mix(window, QColor(0, 0, 0), 0.05);
        t.hover = mix(window, text, 0.08);
        t.line = mix(window, text, 0.20);
        t.lineStrong = mix(window, text, 0.36);
        t.text = text;
        t.muted = mix(text, window, 0.38);
        t.faint = mix(text, window, 0.56);
        t.accent = QColor("#0F62C4");
        t.onAccent = QColor("#FFFFFF");
        t.ok = QColor("#0E8F73");
        t.warn = QColor("#96600A");
        t.err = QColor("#B92B2B");
    }

    has_cache = true;
    cached_ss_len = ss_len;
    cached_win = window.rgba();
    cached_txt = text.rgba();
    cached = t;
    return t;
}

inline QColor severity_color(const QString &sev)
{
    const Tokens t = tokens();
    if (sev == "Crit") return t.err;
    if (sev == "Warn") return t.warn;
    if (sev == "Ok") return t.ok;
    return t.faint;
}

inline QString mutedStyle(int px = 11)
{
    return QString("color: %1; font-size: %2px; background: transparent; border: none; padding: 0px; margin: 0px;")
        .arg(css(tokens().muted))
        .arg(px);
}

inline QString pillStyle(const QColor &color)
{
    return QString(
               "font-size: 10px; font-weight: 700; border: 1px solid %2; border-radius: 4px; "
               "padding: 2px 7px; margin: 0px; color: %1; background: %3;")
        .arg(css(color), rgba(color, 110), rgba(color, 34));
}

inline QString cardFrameStyle(const QString &obj_name, bool sunken = false)
{
    const Tokens t = tokens();
    return QString("#%1 { background: %2; border: 1px solid %3; border-radius: 6px; }")
        .arg(obj_name, css(sunken ? t.sunken : t.card), css(t.line));
}

inline QString accentStripeCardStyle(const QString &obj_name, const QColor &stripe)
{
    const Tokens t = tokens();
    return QString("#%1 { background: %2; border: 1px solid %3; border-left: 3px solid %4; border-radius: 6px; }")
        .arg(obj_name, css(t.card), css(t.line), css(stripe));
}

inline QString tableStyle()
{
    const Tokens t = tokens();
    return QString(
               "QTableWidget { background: %1; border: 1px solid %2; border-radius: 6px; gridline-color: %3; font-size: 11px; }"
               "QHeaderView::section { background: %4; color: %5; border: none; border-bottom: 1px solid %2; padding: 5px 8px; font-weight: 700; }"
               "QTableCornerButton::section { background: %4; border: none; }"
               "QTableWidget::item { padding: 3px 6px; border: none; }")
        .arg(css(t.sunken), css(t.line), rgba(t.line, 90), css(t.card), css(t.muted));
}

inline QString accentButtonStyle()
{
    const Tokens t = tokens();
    return QString(
               "QPushButton { background-color: %1; color: %2; font-weight: 700; border-radius: 4px; "
               "padding: 0px 14px; margin: 0px; border: none; min-width: 0px; min-height: 0px; max-height: none; height: auto; outline: none; }"
               "QPushButton:hover { background-color: %3; }"
               "QPushButton:disabled { background-color: %4; color: %5; }")
        .arg(css(t.accent), css(t.onAccent), css(t.accent.lighter(115)), css(t.hover), css(t.faint));
}

inline QString compactActionButtonStyle()
{
    const Tokens t = tokens();
    return QString(
               "QPushButton { background-color: %1; color: %2; font-size: 11px; font-weight: 600; "
               "border: 1px solid %3; border-radius: 4px; padding: 0px 10px; margin: 0px; "
               "min-width: 0px; min-height: 0px; max-height: none; height: auto; outline: none; }"
               "QPushButton:hover { background-color: %4; border-color: %5; }"
               "QPushButton:disabled { color: %6; background: transparent; border-color: %7; }")
        .arg(css(t.hover), css(t.text), css(t.line), css(t.line), css(t.lineStrong), css(t.faint), css(t.line));
}

inline QString tintButtonStyle(const QColor &color)
{
    const Tokens t = tokens();
    return QString(
               "QPushButton { color: %1; background: %2; border: 1px solid %3; border-radius: 4px; "
               "padding: 0px 10px; margin: 0px; font-size: 11px; font-weight: 600; "
               "min-width: 0px; min-height: 0px; max-height: none; height: auto; outline: none; }"
               "QPushButton:hover { background: %4; border-color: %1; }"
               "QPushButton:disabled { color: %5; background: transparent; border-color: %6; }")
        .arg(css(color), rgba(color, 28), rgba(color, 96), rgba(color, 54), css(t.faint), css(t.line));
}

inline QFormLayout *make_form(QWidget *parent = nullptr)
{
    auto *f = new QFormLayout(parent);
    f->setLabelAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    f->setFormAlignment(Qt::AlignLeft | Qt::AlignTop);
    f->setFieldGrowthPolicy(QFormLayout::ExpandingFieldsGrow);
    f->setHorizontalSpacing(14);
    f->setVerticalSpacing(8);
    return f;
}

inline void configure_combo(QComboBox *cb, int min_popup_width = 0)
{
    cb->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    cb->setMinimumContentsLength(18);
    cb->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
    if (min_popup_width > 0 && cb->view()) {
        cb->view()->setMinimumWidth(min_popup_width);
    }
}

} // namespace PlexusUi
