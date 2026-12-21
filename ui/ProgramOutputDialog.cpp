#include "ProgramOutputDialog.hpp"
#include "PlexusUi.hpp"
#include "obs_laminar_bridge.h"

#include <QFrame>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QJsonDocument>
#include <QPushButton>
#include <QVBoxLayout>

ProgramOutputDialog::ProgramOutputDialog(QWidget *parent)
    : QDialog(parent)
{
    setWindowTitle("Laminar Program Output");
    setMinimumWidth(480);
    resize(500, 410);
    build_ui();

    const QJsonObject state = fetch_state_json();
    populate_controls_from_state(state);
    update_live_widgets(state);

    refresh_timer_ = new QTimer(this);
    refresh_timer_->setInterval(1000);
    connect(refresh_timer_, &QTimer::timeout, this, &ProgramOutputDialog::refresh_live_status);
    refresh_timer_->start();
}

QJsonObject ProgramOutputDialog::fetch_state_json()
{
    char *raw = obs_laminar_program_get_state_json();
    if (!raw) {
        return {};
    }
    const QByteArray bytes(raw);
    obs_laminar_free_string(raw);
    const QJsonDocument doc = QJsonDocument::fromJson(bytes);
    return doc.isObject() ? doc.object() : QJsonObject{};
}

void ProgramOutputDialog::build_ui()
{
    const auto t = PlexusUi::tokens();

    auto *root = new QVBoxLayout(this);
    root->setContentsMargins(16, 14, 16, 14);
    root->setSpacing(10);

    // 1. Header live status card (accent left stripe matching Plexus Forge suite)
    header_card_ = new QFrame(this);
    header_card_->setObjectName("lamHeaderCard");
    header_card_->setFrameShape(QFrame::NoFrame);
    header_card_->setAttribute(Qt::WA_StyledBackground, true);
    header_card_->setStyleSheet(PlexusUi::accentStripeCardStyle("lamHeaderCard", t.accent));

    auto *hl = new QVBoxLayout(header_card_);
    hl->setContentsMargins(12, 10, 12, 10);
    hl->setSpacing(4);

    auto *htop = new QHBoxLayout;
    htop->setSpacing(8);
    auto *title = new QLabel("Laminar Program Output", header_card_);
    title->setStyleSheet(QString("font-size: 13px; font-weight: 700; color: %1; background: transparent; border: none;")
                             .arg(PlexusUi::css(t.text)));
    status_pill_ = new QLabel("IDLE", header_card_);
    status_pill_->setStyleSheet(PlexusUi::pillStyle(t.muted));
    htop->addWidget(title);
    htop->addStretch(1);
    htop->addWidget(status_pill_);
    hl->addLayout(htop);

    subtitle_label_ = new QLabel("Ready to broadcast zero-copy GPU Program video.", header_card_);
    subtitle_label_->setStyleSheet(PlexusUi::mutedStyle(11));
    hl->addWidget(subtitle_label_);
    root->addWidget(header_card_);

    // 2. Output settings card
    auto *out_card = new QFrame(this);
    out_card->setObjectName("lamOutCard");
    out_card->setFrameShape(QFrame::NoFrame);
    out_card->setAttribute(Qt::WA_StyledBackground, true);
    out_card->setStyleSheet(PlexusUi::cardFrameStyle("lamOutCard"));

    auto *ol = new QVBoxLayout(out_card);
    ol->setContentsMargins(12, 10, 12, 10);
    ol->setSpacing(8);

    auto *form = PlexusUi::make_form();
    name_edit_ = new QLineEdit(out_card);
    name_edit_->setPlaceholderText("OBS Program");

    mode_combo_ = new QComboBox(out_card);
    mode_combo_->addItem("Laminar + Spout2 (Dual — Recommended)", 0);
    mode_combo_->addItem("Laminar Native Only", 1);
    mode_combo_->addItem("Spout2 Legacy Only", 2);
    PlexusUi::configure_combo(mode_combo_, 280);

    audio_track_combo_ = new QComboBox(out_card);
    audio_track_combo_->addItem("Disabled (Video Only)", 0);
    audio_track_combo_->addItem("Track 1 (Main Mix — Recommended)", 1);
    audio_track_combo_->addItem("Track 2", 2);
    audio_track_combo_->addItem("Track 3", 3);
    audio_track_combo_->addItem("Track 4", 4);
    audio_track_combo_->addItem("Track 5", 5);
    audio_track_combo_->addItem("Track 6", 6);
    PlexusUi::configure_combo(audio_track_combo_, 280);

    connect(mode_combo_, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) {
        const bool is_spout_only = mode_combo_->currentData().toInt() == 2;
        audio_track_combo_->setEnabled(!is_spout_only);
    });

    form->addRow("Sender name:", name_edit_);
    form->addRow("Protocol:", mode_combo_);
    form->addRow("Audio track:", audio_track_combo_);
    ol->addLayout(form);

    enable_chk_ = new QCheckBox("Enable Program Output now", out_card);
    autostart_chk_ = new QCheckBox("Auto-start with OBS Studio", out_card);
    ol->addWidget(enable_chk_);
    ol->addWidget(autostart_chk_);
    root->addWidget(out_card);

    // 3. Active local streams card (sunken)
    auto *streams_card = new QFrame(this);
    streams_card->setObjectName("lamStreamsCard");
    streams_card->setFrameShape(QFrame::NoFrame);
    streams_card->setAttribute(Qt::WA_StyledBackground, true);
    streams_card->setStyleSheet(PlexusUi::cardFrameStyle("lamStreamsCard", true));

    auto *sl = new QVBoxLayout(streams_card);
    sl->setContentsMargins(12, 10, 12, 10);
    sl->setSpacing(6);

    auto *stop = new QHBoxLayout;
    stop->setSpacing(6);
    auto *stitle = new QLabel("Active Local Streams", streams_card);
    stitle->setStyleSheet(QString("font-size: 11px; font-weight: 700; color: %1; background: transparent; border: none;")
                              .arg(PlexusUi::css(t.text)));

    auto *refresh_btn = new QPushButton("Refresh", streams_card);
    refresh_btn->setFixedHeight(24);
    refresh_btn->setStyleSheet(PlexusUi::compactActionButtonStyle());
    connect(refresh_btn, &QPushButton::clicked, this, &ProgramOutputDialog::refresh_live_status);

    auto *clean_btn = new QPushButton("Clean Orphans", streams_card);
    clean_btn->setFixedHeight(24);
    clean_btn->setStyleSheet(PlexusUi::compactActionButtonStyle());
    connect(clean_btn, &QPushButton::clicked, this, &ProgramOutputDialog::clean_orphans_clicked);

    stop->addWidget(stitle);
    stop->addStretch(1);
    stop->addWidget(refresh_btn);
    stop->addWidget(clean_btn);
    sl->addLayout(stop);

    streams_list_ = new QListWidget(streams_card);
    streams_list_->setMaximumHeight(100);
    streams_list_->setSelectionMode(QAbstractItemView::NoSelection);
    streams_list_->setFocusPolicy(Qt::NoFocus);
    streams_list_->setStyleSheet(QString(
                                     "QListWidget { background: %1; border: 1px solid %2; border-radius: 4px; "
                                     "color: %3; font-family: 'Consolas', 'Cascadia Mono', monospace; font-size: 11px; padding: 2px; }"
                                     "QListWidget::item { padding: 3px 6px; border: none; }")
                                     .arg(PlexusUi::css(t.surface), PlexusUi::css(t.line), PlexusUi::css(t.text)));
    sl->addWidget(streams_list_);

    streams_empty_ = new QLabel("No active Laminar or Spout2 senders detected.", streams_card);
    streams_empty_->setStyleSheet(PlexusUi::mutedStyle(11));
    sl->addWidget(streams_empty_);

    root->addWidget(streams_card);

    // 4. Footer
    auto *footer = new QHBoxLayout;
    footer->setSpacing(8);
    footer_note_ = new QLabel("Zero-copy GPU output · Spout2 compatible", this);
    footer_note_->setStyleSheet(PlexusUi::mutedStyle(10));

    auto *cancel_btn = new QPushButton("Cancel", this);
    cancel_btn->setFixedHeight(30);
    cancel_btn->setMinimumWidth(82);
    cancel_btn->setStyleSheet(PlexusUi::compactActionButtonStyle());
    connect(cancel_btn, &QPushButton::clicked, this, &QDialog::reject);

    auto *apply_btn = new QPushButton("Apply", this);
    apply_btn->setFixedHeight(30);
    apply_btn->setMinimumWidth(88);
    apply_btn->setDefault(true);
    apply_btn->setStyleSheet(PlexusUi::accentButtonStyle());
    connect(apply_btn, &QPushButton::clicked, this, &ProgramOutputDialog::apply_clicked);

    footer->addWidget(footer_note_);
    footer->addStretch(1);
    footer->addWidget(cancel_btn);
    footer->addWidget(apply_btn);
    root->addLayout(footer);
}

void ProgramOutputDialog::reload_from_backend()
{
    const QJsonObject state = fetch_state_json();
    populate_controls_from_state(state);
    update_live_widgets(state);
}

void ProgramOutputDialog::populate_controls_from_state(const QJsonObject &state)
{
    name_edit_->setText(state["sender_name"].toString("OBS Program"));
    const int mode = qBound(0, state["broadcast_mode"].toInt(0), 2);
    const int idx = mode_combo_->findData(mode);
    mode_combo_->setCurrentIndex(idx >= 0 ? idx : 0);

    const int track = qBound(0, state["audio_track"].toInt(1), 6);
    const int tidx = audio_track_combo_->findData(track);
    audio_track_combo_->setCurrentIndex(tidx >= 0 ? tidx : 1);
    audio_track_combo_->setEnabled(mode != 2);

    enable_chk_->setChecked(state["enabled"].toBool(false));
    autostart_chk_->setChecked(state["auto_start"].toBool(false));
}

void ProgramOutputDialog::update_live_widgets(const QJsonObject &state)
{
    const auto t = PlexusUi::tokens();
    const bool is_live = state["is_live"].toBool(false);
    const int w = state["width"].toInt(0);
    const int h = state["height"].toInt(0);
    const qint64 frames = static_cast<qint64>(state["frame_count"].toDouble(0));
    const int mode = qBound(0, state["broadcast_mode"].toInt(0), 2);
    const int track = qBound(0, state["audio_track"].toInt(1), 6);

    const char *mode_label = (mode == 1) ? "Laminar Native" : (mode == 2 ? "Spout2 Legacy" : "Laminar + Spout2 Dual");
    const QString audio_label = (mode == 2 || track == 0)
                                    ? QString("Video only")
                                    : QString("Track %1 audio").arg(track);

    header_card_->setStyleSheet(PlexusUi::accentStripeCardStyle("lamHeaderCard", is_live ? t.ok : t.accent));
    if (is_live) {
        status_pill_->setText(w > 0 && h > 0 ? QString("LIVE · %1×%2").arg(w).arg(h) : QString("LIVE"));
        status_pill_->setStyleSheet(PlexusUi::pillStyle(t.ok));
        subtitle_label_->setText(QString("%1 · %2 · %3 frames sent").arg(mode_label, audio_label).arg(frames));
    } else {
        status_pill_->setText("IDLE");
        status_pill_->setStyleSheet(PlexusUi::pillStyle(t.muted));
        subtitle_label_->setText(QString("Mode: %1 · %2 · Program output is paused.").arg(mode_label, audio_label));
    }

    streams_list_->clear();
    const QJsonArray streams = state["streams"].toArray();
    for (const QJsonValue &val : streams) {
        const QJsonObject s = val.toObject();
        const QString sname = s["name"].toString();
        const QString proto = s["protocol"].toString();
        const bool also_sp2 = s["also_spout2"].toBool(false);
        const bool has_audio = s["has_audio"].toBool(false);
        const int sw = s["width"].toInt(0);
        const int sh = s["height"].toInt(0);

        QString proto_badge;
        if (proto == "LaminarV1" && also_sp2) {
            proto_badge = "Laminar+Spout2";
        } else if (proto == "LaminarV1") {
            proto_badge = "Laminar";
        } else {
            proto_badge = "Spout2";
        }

        const QString audio_tag = has_audio ? " · Audio" : "";
        streams_list_->addItem(QString("%1  ·  %2  ·  %3×%4%5").arg(sname, proto_badge).arg(sw).arg(sh).arg(audio_tag));
    }

    const bool has_streams = !streams.isEmpty();
    streams_list_->setVisible(has_streams);
    streams_empty_->setVisible(!has_streams);
}

void ProgramOutputDialog::refresh_live_status()
{
    update_live_widgets(fetch_state_json());
}

void ProgramOutputDialog::clean_orphans_clicked()
{
    const uint32_t cleaned = obs_laminar_clean_orphans();
    footer_note_->setText(cleaned > 0
                              ? QString("Cleaned %1 orphaned stream slot(s).").arg(cleaned)
                              : QString("No orphaned stream slots found."));
    refresh_live_status();
}

void ProgramOutputDialog::apply_clicked()
{
    QJsonObject cfg;
    const QString name = name_edit_->text().trimmed();
    cfg["sender_name"] = name.isEmpty() ? QString("OBS Program") : name;
    cfg["broadcast_mode"] = mode_combo_->currentData().toInt();
    cfg["audio_track"] = audio_track_combo_->currentData().toInt();
    cfg["enabled"] = enable_chk_->isChecked();
    cfg["auto_start"] = autostart_chk_->isChecked();

    const QByteArray payload = QJsonDocument(cfg).toJson(QJsonDocument::Compact);
    if (obs_laminar_program_apply_config_json(payload.constData())) {
        accept();
    } else {
        footer_note_->setText("Could not apply Program Output settings.");
    }
}
