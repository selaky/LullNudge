import sys
import traceback
from PySide6.QtCore import (Qt, QTimer, QRect, QRectF, Signal, QPoint)
from PySide6.QtGui import (QPainter, QColor, QAction, QLinearGradient, 
                           QFont, QBrush, QPen, QCursor, QPainterPath)
from PySide6.QtWidgets import (QApplication, QWidget, QVBoxLayout, QLabel, 
                               QMenu, QMessageBox, QPushButton)
import winsound  # 仅限Windows

# ================= 强力防闪退错误捕获 =================
def global_exception_hook(exctype, value, tb):
    error_msg = "".join(traceback.format_exception(exctype, value, tb))
    print(error_msg)
    
    app = QApplication.instance()
    if not app:
        app = QApplication(sys.argv)
        
    msg = QMessageBox()
    msg.setIcon(QMessageBox.Critical)
    msg.setWindowTitle("程序发生错误")
    msg.setText("发生了一个错误导致程序崩溃：")
    msg.setDetailedText(error_msg)
    msg.exec()
    sys.exit(1)

sys.excepthook = global_exception_hook

# ================= 配置参数 =================
WORK_DURATION = 20 * 60        # 20分钟
BONUS_WINDOW = 3 * 60          # 3分钟
MAX_VALID_TIME = WORK_DURATION + BONUS_WINDOW 

REST_SHORT = 30                # 30秒
REST_LONG = 10 * 60            # 10分钟

# ================= 颜色配置 =================
COLOR_BG = QColor(20, 20, 20, 60)
COLOR_BORDER = QColor(255, 255, 255, 50)

COLOR_NORMAL = QColor(0, 191, 255, 240)    # 深天蓝
COLOR_BONUS = QColor(255, 215, 0, 240)     # 黄金色
COLOR_OVERTIME = QColor(255, 69, 58, 240)  # 警示红

COLOR_DOT_ACTIVE = QColor(255, 255, 255, 255)
COLOR_DOT_INACTIVE = QColor(0, 0, 0, 100)

# ================= 声音模块 =================
class SoundPlayer:
    @staticmethod
    def play_beep(type_):
        try:
            if type_ == 'start_bonus': winsound.Beep(880, 150)
            elif type_ == 'mid_bonus': 
                winsound.Beep(880, 100); winsound.Beep(1100, 100)
            elif type_ == 'end_bonus': winsound.Beep(440, 300)
            elif type_ == 'rest_finished': winsound.Beep(1000, 400)
        except: pass

# ================= 休息遮罩窗口 =================
class RestOverlay(QWidget):
    finished = Signal()

    def __init__(self):
        super().__init__()
        # 1. 修复点：移除 Qt.Tool，保留 Frameless 和 StaysOnTop
        self.setWindowFlags(Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint)
        self.setAttribute(Qt.WA_TranslucentBackground)
        
        self.layout = QVBoxLayout(self)
        self.layout.setAlignment(Qt.AlignCenter)
        
        self.lbl_timer = QLabel("00:00")
        self.lbl_timer.setFont(QFont("Segoe UI", 90, QFont.Bold))
        self.lbl_timer.setStyleSheet("color: white;")
        self.lbl_timer.setAlignment(Qt.AlignCenter)
        self.layout.addWidget(self.lbl_timer)
        
        self.lbl_info = QLabel("")
        self.lbl_info.setFont(QFont("Microsoft YaHei", 14))
        self.lbl_info.setStyleSheet("color: #ddd;")
        self.lbl_info.setAlignment(Qt.AlignCenter)
        self.layout.addWidget(self.lbl_info)

        self.lbl_score_gain = QLabel("")
        self.lbl_score_gain.setFont(QFont("Microsoft YaHei", 24, QFont.Bold))
        self.lbl_score_gain.setStyleSheet("color: #FFD700; margin-top: 10px;")
        self.lbl_score_gain.setAlignment(Qt.AlignCenter)
        self.layout.addWidget(self.lbl_score_gain)

        self.lbl_total = QLabel("")
        self.lbl_total.setFont(QFont("Microsoft YaHei", 12))
        self.lbl_total.setStyleSheet("color: #bbb; margin-top: 20px;")
        self.lbl_total.setAlignment(Qt.AlignCenter)
        self.layout.addWidget(self.lbl_total)

        self.btn_close = QPushButton("×", self)
        self.btn_close.setFixedSize(40, 40)
        self.btn_close.setCursor(Qt.PointingHandCursor)
        self.btn_close.setStyleSheet("""
            QPushButton {
                background-color: rgba(255, 255, 255, 20);
                color: rgba(255, 255, 255, 100);
                border-radius: 20px;
                font-size: 24px;
                border: none;
            }
            QPushButton:hover {
                background-color: rgba(200, 50, 50, 180);
                color: white;
            }
        """)
        self.btn_close.clicked.connect(self.early_stop)

        self.timer = QTimer(self)
        self.timer.timeout.connect(self.tick)
        self.remaining_seconds = 0

    def resizeEvent(self, event):
        # 确保关闭按钮始终在右上角
        self.btn_close.move(self.width() - 60, 20)
        super().resizeEvent(event)

    # 修正：start_rest 必须与 resizeEvent 对齐，不能缩进在里面
    def start_rest(self, duration, info_text, potential_score, current_total):
        # 1. 计算所有屏幕的联合几何形状
        total_rect = QRect()
        screens = QApplication.screens()
        for screen in screens:
            total_rect = total_rect.united(screen.geometry())

        # 2. 设置内容
        self.remaining_seconds = duration
        self.lbl_info.setText(info_text)
        self.lbl_score_gain.setText(f"+{potential_score}")
        self.lbl_total.setText(f"当前已有积分: {current_total}")
        self.update_label()
        
        # 4. 关键修复：锁定窗口大小，防止 show() 时被布局压缩
        self.setFixedSize(total_rect.width(), total_rect.height())
        self.move(total_rect.x(), total_rect.y())
        
        # 5. 显示窗口
        self.show()
        
        # 6. 双重保险：再次强制覆盖位置
        self.setGeometry(total_rect)

        # 7. 针对单显示器用户的终极方案：直接调用系统全屏
        if len(screens) == 1:
            self.showFullScreen()

        self.timer.start(1000)

    def paintEvent(self, event):
        # 手动绘制全屏半透明背景
        painter = QPainter(self)
        # 黑色背景，透明度235
        painter.setBrush(QColor(0, 0, 0, 235)) 
        painter.setPen(Qt.NoPen)
        painter.drawRect(self.rect())
        # 继续绘制子控件（如果不调用super可能导致子控件不刷新，但在Qt中通常画背景不需要）

        
    def tick(self):
        self.remaining_seconds -= 1
        if self.remaining_seconds <= 0:
            self.end_rest()
        else:
            self.update_label()
            
    def update_label(self):
        mins, secs = divmod(self.remaining_seconds, 60)
        self.lbl_timer.setText(f"{mins:02d}:{secs:02d}")
        
    def end_rest(self):
        self.timer.stop()
        self.hide()
        SoundPlayer.play_beep('rest_finished')
        self.finished.emit()

    def early_stop(self):
        self.timer.stop()
        self.hide()
        self.finished.emit() 

# ================= 主悬浮胶囊 =================
class MiniMonitor(QWidget):
    def __init__(self):
        super().__init__()
        # 主窗口依然保留 Tool 属性，以保证其作为悬浮窗的行为
        self.setWindowFlags(Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.Tool)
        self.setAttribute(Qt.WA_TranslucentBackground)
        
        self.w_width = 14
        self.w_height = 160
        
        screen = QApplication.primaryScreen()
        if screen:
            geo = screen.availableGeometry()
            self.setGeometry(
                geo.width() - self.w_width,
                (geo.height() - self.w_height) // 2,
                self.w_width,
                self.w_height
            )
        else:
            self.setGeometry(1900, 500, self.w_width, self.w_height)

        self.work_seconds = 0
        self.cycle_count = 0 
        self.total_score = 0
        self.pending_points = 0
        
        self.triggers = {17: False, 20: False, 23: False}

        self.timer = QTimer(self)
        self.timer.timeout.connect(self.on_tick)
        self.timer.start(1000)

        self.overlay = RestOverlay()
        self.overlay.finished.connect(self.on_rest_finished)

    def on_tick(self):
        self.work_seconds += 1
        
        s_bon = WORK_DURATION - BONUS_WINDOW
        m_bon = WORK_DURATION
        e_bon = WORK_DURATION + BONUS_WINDOW
        
        if self.work_seconds == s_bon and not self.triggers[17]:
            SoundPlayer.play_beep('start_bonus'); self.triggers[17] = True
        elif self.work_seconds == m_bon and not self.triggers[20]:
            SoundPlayer.play_beep('mid_bonus'); self.triggers[20] = True
        elif self.work_seconds == e_bon and not self.triggers[23]:
            SoundPlayer.play_beep('end_bonus'); self.triggers[23] = True
        
        self.update()

    def paintEvent(self, event):
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)

        ratio = min(1.0, self.work_seconds / MAX_VALID_TIME)
        
        is_bonus = abs(self.work_seconds - WORK_DURATION) <= BONUS_WINDOW
        is_overtime = self.work_seconds > MAX_VALID_TIME

        if is_overtime:
            c = COLOR_OVERTIME
            h = self.w_height
        elif is_bonus:
            c = COLOR_BONUS
            h = self.w_height * ratio
        else:
            c = COLOR_NORMAL
            h = self.w_height * ratio

        rect = QRectF(0, 0, self.w_width, self.w_height)
        
        painter.setPen(QPen(COLOR_BORDER, 1))
        painter.setBrush(COLOR_BG)
        painter.drawRoundedRect(rect, self.w_width/2, self.w_width/2)

        painter.save()
        path = QPainterPath() 
        path.addRoundedRect(rect, self.w_width/2, self.w_width/2)
        painter.setClipPath(path)

        fill_rect = QRectF(0, self.w_height - h, self.w_width, h)
        painter.setPen(Qt.NoPen)
        painter.setBrush(c)
        painter.drawRect(fill_rect)
        painter.restore()

        # 绘制阶段点
        dot_size = 4
        gap = 8
        bottom_margin = 12
        start_y = self.w_height - bottom_margin
        
        for i in range(3):
            if self.cycle_count >= i:
                painter.setBrush(COLOR_DOT_ACTIVE)
            else:
                painter.setBrush(COLOR_DOT_INACTIVE)
            
            painter.setPen(Qt.NoPen)
            cy = start_y - (i * (dot_size + gap))
            center = QPoint(int(self.w_width/2), int(cy))
            painter.drawEllipse(center, dot_size/2, dot_size/2)

    def mousePressEvent(self, event):
        if event.button() == Qt.LeftButton:
            self.trigger_rest()
        elif event.button() == Qt.RightButton:
            self.show_context_menu(QCursor.pos())

    def show_context_menu(self, pos):
        menu = QMenu()
        menu.setStyleSheet("""
            QMenu { background-color: #2b2b2b; color: #ddd; border: 1px solid #444; }
            QMenu::item { padding: 5px 20px; }
            QMenu::item:selected { background-color: #444; }
        """)
        
        score_action = QAction(f"当前总积分: {self.total_score}", self)
        score_action.setEnabled(False)
        menu.addAction(score_action)
        menu.addSeparator()
        
        reset_action = QAction("重置计时", self)
        reset_action.triggered.connect(self.reset_timer_only)
        menu.addAction(reset_action)
        
        quit_action = QAction("退出", self)
        quit_action.triggered.connect(QApplication.quit)
        menu.addAction(quit_action)
        
        menu.exec(pos)

    def reset_timer_only(self):
        self.work_seconds = 0
        self.triggers = {k:False for k in self.triggers}
        self.update()

    def trigger_rest(self):
        if self.cycle_count == 2:
            duration = REST_LONG
            type_str = "大休息"
            base_points = 50
        else:
            duration = REST_SHORT
            type_str = f"小休息 ({self.cycle_count+1}/3)"
            base_points = 10
            
        diff = abs(self.work_seconds - WORK_DURATION)
        if diff <= BONUS_WINDOW:
            multiplier = 2
            note = "双倍生效"
        else:
            multiplier = 1
            note = "基础分"
            
        self.pending_points = base_points * multiplier
        
        self.timer.stop()
        self.overlay.start_rest(duration, 
                                f"{type_str} - {note}", 
                                self.pending_points,
                                self.total_score)

    def on_rest_finished(self):
        self.total_score += self.pending_points
        self.cycle_count = (self.cycle_count + 1) % 3
        
        self.work_seconds = 0
        self.triggers = {k:False for k in self.triggers}
        self.timer.start()
        self.update()

if __name__ == "__main__":
    try:
        app = QApplication(sys.argv)
        monitor = MiniMonitor()
        monitor.show()
        sys.exit(app.exec())
    except Exception as e:
        traceback.print_exc()
