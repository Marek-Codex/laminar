#pragma once

#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QFrame>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QTimer>

class ProgramOutputDialog : public QDialog {
    Q_OBJECT

public:
    explicit ProgramOutputDialog(QWidget *parent = nullptr);
    void reload_from_backend();

private slots:
    void refresh_live_status();
    void clean_orphans_clicked();
    void apply_clicked();

private:
    void build_ui();
    QJsonObject fetch_state_json();
    void populate_controls_from_state(const QJsonObject &state);
    void update_live_widgets(const QJsonObject &state);

    QFrame *header_card_ = nullptr;
    QLabel *status_pill_ = nullptr;
    QLabel *subtitle_label_ = nullptr;

    QLineEdit *name_edit_ = nullptr;
    QComboBox *mode_combo_ = nullptr;
    QComboBox *audio_track_combo_ = nullptr;
    QCheckBox *enable_chk_ = nullptr;
    QCheckBox *autostart_chk_ = nullptr;

    QListWidget *streams_list_ = nullptr;
    QLabel *streams_empty_ = nullptr;
    QLabel *footer_note_ = nullptr;

    QTimer *refresh_timer_ = nullptr;
};
