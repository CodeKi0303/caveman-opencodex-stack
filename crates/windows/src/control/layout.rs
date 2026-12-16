use super::*;
use windows_sys::Win32::UI::Controls::{
    CB_SETCUEBANNER, DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
};

pub(super) const WIDTH: i32 = 916;
pub(super) const HEIGHT: i32 = 648;
const RAIL: i32 = 196;
const LEFT: i32 = 232;
const FULL: i32 = 648;
const NAV: [i32; 8] = [LOCAL, SAVED, APPS, CLIENTS, PERSONAL, REMOTE, PODS, POD_HUB];

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}
const INK: u32 = rgb(23, 42, 60);
const MUTED: u32 = rgb(75, 97, 116);
const PAPER: u32 = rgb(255, 255, 255);
const SIDE: u32 = rgb(241, 245, 249);
const LINE: u32 = rgb(210, 220, 229);
const BRAND: u32 = rgb(0, 104, 95);
const SELECTED: u32 = rgb(215, 237, 233);
const WARNING: u32 = rgb(162, 50, 25);

pub(super) struct Form {
    pub h: HWND,
    pub normal: HFONT,
    pub heading: HFONT,
    pub title: HFONT,
    pub page: i32,
}
impl Form {
    fn add(&self, id: i32, class: &str, value: &str, bounds: [i32; 4], style: u32) {
        if !item(self.h, id).is_null() {
            if !value.is_empty() && matches!(class, "STATIC" | "BUTTON") {
                set(self.h, id, value);
            }
            return;
        }
        let [x, y, w, height] = bounds.map(scale);
        let ex = if class == "EDIT" && id != OUTPUT {
            WS_EX_CLIENTEDGE
        } else {
            0
        };
        let font = match id {
            HEADER => self.title,
            TITLE => self.heading,
            STATE
            | NOTICE
            | POD_CAPTION
            | NET_PATH
            | NET_SERVICE
            | NET_ADMIN
            | DELETE_DETAILS
            | DELETE_LABEL
            | 40..=45
            | 410..=419 => self.heading,
            _ if class == "BUTTON" && style & BS_OWNERDRAW as u32 == BS_OWNERDRAW as u32 => {
                self.heading
            }
            _ => self.normal,
        };
        unsafe {
            let child = CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(value).as_ptr(),
                WS_CHILD | style | if self.page == 0 { WS_VISIBLE } else { 0 },
                x,
                y,
                w,
                height,
                self.h,
                id as _,
                null_mut(),
                null(),
            );
            SetWindowLongPtrW(child, GWLP_USERDATA, self.page as isize);
            SendMessageW(child, WM_SETFONT, font as usize, 1);
        }
    }
    fn label(&self, id: i32, x: i32, y: i32, w: i32, value: &str) {
        self.add(id, "STATIC", value, [x, y, w, 24], SS_NOPREFIX);
    }
    fn body(&self, id: i32, y: i32, value: &str) {
        self.add(id, "STATIC", value, [LEFT, y, FULL, 46], SS_NOPREFIX);
    }
    fn button(&self, id: i32, x: i32, y: i32, w: i32, value: &str) {
        self.add(
            id,
            "BUTTON",
            value,
            [x, y, w, 38],
            WS_TABSTOP | BS_OWNERDRAW as u32,
        );
    }
    fn check(&self, id: i32, x: i32, y: i32, w: i32, value: &str) {
        self.add(
            id,
            "BUTTON",
            value,
            [x, y, w, 28],
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        );
    }
    fn edit(&self, id: i32, x: i32, y: i32, w: i32, hint: &str) {
        let mask = if matches!(id, PASSWORD | CALLBACK | ISSUE_PASS | SHARED_KEY) {
            ES_PASSWORD
        } else {
            0
        };
        self.add(
            id,
            "EDIT",
            "",
            [x, y, w, 32],
            WS_TABSTOP | (ES_AUTOHSCROLL | mask) as u32,
        );
        unsafe {
            SendMessageW(
                item(self.h, id),
                EM_SETLIMITTEXT,
                match id {
                    PASSWORD | ISSUE_PASS => 0, // Native single-line edit maximum.
                    CALLBACK => 8192,
                    SHARED_KEY => 4096,
                    SHARED_URL | PROXY_URL => 512,
                    HUB_MODEL | SHARED_MODEL | LIVE_MODEL | PC_MODEL => 128,
                    _ => 1024,
                },
                0,
            );
            SendMessageW(
                item(self.h, id),
                EM_SETCUEBANNER,
                1,
                wide(hint).as_ptr() as isize,
            );
        }
    }
    fn combo(&self, id: i32, x: i32, y: i32, w: i32) {
        self.add(
            id,
            "COMBOBOX",
            "",
            [x, y, w, 200],
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
        );
    }
    pub fn build(&mut self) {
        self.page = 0;
        self.add(
            TITLE,
            "STATIC",
            "CaveCodex Hub",
            [22, 22, 164, 37],
            SS_NOPREFIX,
        );
        self.add(STATE, "STATIC", "", [23, 64, 166, 50], SS_NOPREFIX);
        self.label(40, 24, 122, 154, t("내 기기", "MY DEVICES"));
        self.button(LOCAL, 12, 148, 172, t("이 PC", "This PC"));
        self.button(CLIENTS, 12, 191, 172, t("원격 PC", "Remote PC"));
        self.button(PERSONAL, 12, 234, 172, t("모델 및 동기화", "Models & sync"));
        self.button(APPS, 12, 277, 172, t("앱별 설정", "App settings"));
        self.button(SAVED, 12, 320, 172, t("저장된 연결", "Profiles"));
        self.label(41, 24, 368, 154, t("내 서버", "MY SERVER"));
        self.button(REMOTE, 12, 394, 172, t("SSH로 준비", "Set up via SSH"));
        self.button(PODS, 12, 437, 172, t("내 Pod", "My Pods"));
        self.button(
            POD_HUB,
            12,
            480,
            172,
            t("Pod 구성·업데이트", "Pod & updates"),
        );
        self.button(RELEASES, 12, 546, 172, t("릴리스 보기", "Releases"));
        self.button(LANG, 12, 589, 172, t("English", "한국어"));
        self.add(HEADER, "STATIC", "", [LEFT, 28, FULL, 40], SS_NOPREFIX);
        self.body(DESCRIPTION, 80, "");
        self.label(NOTICE, LEFT, 512, FULL, "");
        self.add(
            OUTPUT,
            "EDIT",
            "",
            [LEFT, 542, FULL, 88],
            WS_VSCROLL | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
        );
        self.connection();
        self.server();
        self.devices();
        self.extras();
        self.pod_tools();
    }
    fn pod_tools(&mut self) {
        self.page = POD_HUB;
        self.label(
            551,
            LEFT,
            136,
            FULL,
            t(
                "설치 버전과 인증 상태",
                "Installed versions and authentication",
            ),
        );
        self.add(HUB_STATE, "STATIC", "", [LEFT, 168, FULL, 51], SS_NOPREFIX);
        self.button(
            SHOW_COMPONENTS,
            LEFT,
            225,
            160,
            t("구성 확인", "Check status"),
        );
        self.button(HUB_LOGIN, 402, 225, 161, t("풀 OAuth 로그인", "Pool OAuth"));
        self.button(HUB_MAIN_LOGIN, 573, 225, 135, t("기본 OAuth", "Main OAuth"));
        self.button(HUB_UPGRADE, 718, 225, 162, t("도구 갱신", "Update tool"));
        self.label(
            552,
            LEFT,
            285,
            FULL,
            t(
                "Pod 안에서 응답 검사  ·  Codex 공급자 openai",
                "Pod response test  ·  Codex provider openai",
            ),
        );
        self.edit(
            HUB_MODEL,
            LEFT,
            317,
            439,
            t(
                "모델 ID 또는 caveman-local/모델ID",
                "Model ID or caveman-local/model-id",
            ),
        );
        self.button(
            HUB_TEST,
            682,
            314,
            198,
            t("실제 요청 검사…", "Test response…"),
        );
        self.button(
            HUB_SHARED,
            LEFT,
            379,
            310,
            t("공유 로컬 모델 연결", "Connect shared model"),
        );
        self.button(
            HUB_UPDATE,
            555,
            379,
            325,
            t("구성 업데이트 및 복구", "Update or recover Pod"),
        );
        self.button(HUB_BACK, LEFT, 441, 145, t("Pod 목록", "My Pods"));
        self.button(HUB_POOL, 389, 441, 153, t("풀 모드 전환", "Enable pool"));
        self.button(HUB_DEVICE, 554, 441, 145, t("기기 코드", "Device code"));
        self.button(
            HUB_LOGOUT,
            711,
            441,
            169,
            t("기본 로그아웃", "Sign out main"),
        );

        self.page = SHARED_PAGE;
        self.label(
            553,
            LEFT,
            134,
            FULL,
            t(
                "OpenAI 호환 API 주소  ·  Pod에서 접근 가능한 주소",
                "OpenAI-compatible base URL reachable from the Pod",
            ),
        );
        self.edit(SHARED_URL, LEFT, 163, FULL, "https://models.example.org/v1");
        self.label(
            554,
            LEFT,
            209,
            315,
            t("이 사용자의 API 키  ·  선택", "Your API key  ·  optional"),
        );
        self.label(
            555,
            568,
            209,
            312,
            t("모델 ID  ·  선택", "Model ID  ·  optional"),
        );
        self.edit(
            SHARED_KEY,
            LEFT,
            237,
            319,
            t("필요할 때만 입력", "Only when needed"),
        );
        self.edit(
            SHARED_MODEL,
            568,
            237,
            312,
            t("비우면 전체 목록 확인", "Blank to list all"),
        );
        self.check(
            SHARED_RESPONSES,
            LEFT,
            282,
            FULL,
            t(
                "Responses API 사용  ·  기본값은 Chat Completions",
                "Use Responses API instead of Chat Completions",
            ),
        );
        self.check(
            SHARED_HTTP,
            LEFT,
            315,
            FULL,
            t(
                "신뢰한 사설망의 HTTP 허용  ·  암호화되지 않음",
                "Allow unencrypted HTTP on a trusted private network",
            ),
        );
        self.body(556,355,t("모델은 caveman-local/모델ID로 추가됩니다. 기기의 openai 설정과 Pod의 OpenAI 로그인은 유지됩니다.","Local models use caveman-local/model-id. Keep Codex on openai and preserve Pod login."));
        self.button(SHARED_BACK, LEFT, 427, 180, t("Pod 구성", "Back to Pod"));
        self.button(
            SHARED_TEST,
            424,
            427,
            207,
            t("목록 확인…", "Check catalog…"),
        );
        self.button(
            SHARED_ADD,
            643,
            427,
            237,
            t("이 Pod에 연결…", "Connect to this Pod…"),
        );
    }

    fn connection(&mut self) {
        self.page = CONNECT;
        self.label(
            410,
            LEFT,
            146,
            FULL,
            t("연결 파일 (.caveconn)", "Connection file (.caveconn)"),
        );
        self.edit(
            PATH,
            LEFT,
            177,
            494,
            t(
                "이 PC에 저장한 파일을 선택하세요",
                "Choose a file saved on this PC",
            ),
        );
        self.button(PICK, 738, 174, 142, t("파일 선택…", "Browse…"));
        self.label(411, LEFT, 242, FULL, t("파일 암호", "File password"));
        self.edit(
            PASSWORD,
            LEFT,
            273,
            494,
            t(
                "암호 없이 발급했다면 비워 두세요",
                "Leave blank if issued without a password",
            ),
        );
        self.button(IMPORT, 738, 270, 142, t("이 PC 연결", "Connect"));
        self.check(
            CODEX_ONLY,
            LEFT,
            333,
            FULL,
            t(
                "Codex만 연결  ·  선택을 해제하면 감지된 Claude에도 적용합니다.",
                "Connect only Codex  ·  Clear to also configure detected Claude apps.",
            ),
        );
        self.label(
            412,
            LEFT,
            393,
            FULL,
            t("연결 파일이 없나요?", "Need a connection file?"),
        );
        self.label(
            151,
            LEFT,
            436,
            422,
            t(
                "내 서버를 SSH로 준비하거나 연결 파일을 받으세요.",
                "Get a device file or prepare your own server.",
            ),
        );
        self.button(
            TO_SETUP,
            666,
            427,
            214,
            t("서버 준비 시작", "Set up a server"),
        );

        self.page = DASH;
        self.edit(
            LIVE_MODEL,
            LEFT,
            133,
            398,
            t(
                "검사할 모델 ID · 비우면 현재 기본값",
                "Test model ID or current default",
            ),
        );
        self.button(
            LIVE_ACTIVE,
            644,
            130,
            236,
            t("실제 Codex 요청…", "Test Codex request…"),
        );
        self.body(SUMMARY, 173, "");
        self.body(NEXT_STEP, 233, "");
        self.button(PRIMARY, LEFT, 288, 216, "");
        self.button(SYNC, 460, 288, 188, t("모델 동기화", "Sync models"));
        self.button(TO_APPS, 660, 288, 220, t("앱별 설정", "Manage apps"));
        self.check(
            COMPRESS,
            LEFT,
            362,
            208,
            t("요청 압축", "Compress requests"),
        );
        self.check(
            STARTUP,
            460,
            362,
            420,
            t(
                "Windows 로그인 시 브리지 실행",
                "Start Bridge when I sign in",
            ),
        );
        self.button(
            ADD_PROFILE,
            LEFT,
            426,
            216,
            t("새 연결 가져오기", "Import a profile"),
        );
        self.button(TO_SAVED, 460, 426, 188, t("서버 전환", "Switch profile"));

        self.button(
            TO_PERSONAL,
            660,
            426,
            220,
            t("모델 및 동기화", "Models & sync"),
        );

        self.page = PERSONAL;
        self.label(
            450,
            LEFT,
            138,
            FULL,
            t("OpenCodex 대시보드", "OpenCodex dashboard"),
        );
        self.add(
            DASHBOARD_ACCESS,
            "STATIC",
            "",
            [LEFT, 174, 395, 48],
            SS_NOPREFIX,
        );
        self.button(
            WEB_OPEN,
            642,
            170,
            238,
            t("대시보드 열기", "Open dashboard"),
        );
        self.label(451, LEFT, 245, FULL, t("이 PC의 Codex", "Codex on this PC"));
        self.add(
            PERSONAL_STATE,
            "STATIC",
            "",
            [LEFT, 280, 396, 46],
            SS_NOPREFIX,
        );
        self.button(
            APPLY_CODEX,
            642,
            275,
            238,
            t("Codex만 연결", "Connect Codex only"),
        );
        self.label(
            452,
            LEFT,
            342,
            FULL,
            t("내 모델과 기기별 반영 상태", "My models and device status"),
        );
        self.add(
            453,
            "STATIC",
            t(
                "원본 웹에서 바꾼 모델 목록과 설정을 이 PC에 반영합니다.",
                "Apply the latest model catalog and preference on this PC.",
            ),
            [LEFT, 385, 396, 56],
            SS_NOPREFIX,
        );
        self.button(
            DASHBOARD_SYNC,
            642,
            381,
            238,
            t("이 PC 동기화", "Sync this PC"),
        );
        self.button(
            TO_MODELS,
            LEFT,
            449,
            310,
            t("기본 모델 및 동기화", "Model & device sync"),
        );
        self.button(
            SHARED_OPEN,
            555,
            449,
            325,
            t("공유 모델 연결 · SSH", "Shared model via SSH"),
        );
        self.page = MODEL_EDITOR;
        self.label(569, LEFT, 133, FULL, t("내 기본 모델", "My default model"));
        self.combo(CHOOSE_MODEL, LEFT, 164, 455);
        self.button(LOAD_MODELS, 700, 160, 180, t("목록 확인", "Load models"));
        self.label(MODEL_DETAILS, LEFT, 207, FULL, "");
        self.check(
            MODEL_AUTO,
            LEFT,
            246,
            320,
            t("내 기기 자동 동기화", "Auto-sync my devices"),
        );
        self.button(MODEL_SAVE, 557, 239, 151, t("변경 저장…", "Save…"));
        self.button(
            MODEL_PUSH,
            718,
            239,
            162,
            t("지금 모두 동기화", "Sync all now"),
        );
        self.label(
            570,
            LEFT,
            298,
            FULL,
            t(
                "내 기기의 최근 보고  ·  설정 파일 기준",
                "Latest device reports  ·  settings files",
            ),
        );
        self.add(
            MODEL_STATES,
            "EDIT",
            "",
            [LEFT, 328, FULL, 100],
            WS_VSCROLL | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
        );
        self.button(MODEL_BACK, LEFT, 450, 186, t("돌아가기", "Back"));

        self.page = SAVED;
        self.label(
            414,
            LEFT,
            140,
            FULL,
            t("이 PC의 연결 목록", "Profiles saved on this PC"),
        );
        self.combo(PROFILES, LEFT, 176, 354);
        self.button(ACTIVATE, 600, 170, 136, t("서버 전환", "Switch"));
        self.button(REMOVE, 748, 170, 132, t("삭제", "Remove"));
        self.button(
            ADD_SAVED,
            LEFT,
            235,
            210,
            t("연결 파일 가져오기", "Import a profile"),
        );
        self.label(415, LEFT, 323, FULL, t("OpenCodex 웹", "OpenCodex web"));
        self.body(135, 359, "");
        self.button(
            ADMIN_OPEN,
            LEFT,
            419,
            246,
            t("웹 화면 열기", "Open web page"),
        );
        self.button(
            ADMIN_COPY,
            490,
            419,
            224,
            t("웹 암호 복사", "Copy password"),
        );

        self.page = APPS;
        self.label(
            416,
            LEFT,
            133,
            275,
            t("이 PC의 Codex 연결", "Codex on this PC"),
        );
        self.check(
            INCLUDE_CLAUDE,
            528,
            127,
            352,
            t("Claude도 함께 연결", "Also connect Claude"),
        );
        self.add(APP_STATE, "STATIC", "", [LEFT, 163, FULL, 39], SS_NOPREFIX);
        self.button(APPLY, LEFT, 206, 200, t("연결 설정 적용", "Apply settings"));
        self.button(
            RESTORE,
            444,
            206,
            200,
            t("기존 설정 복원", "Restore settings"),
        );
        self.button(
            RECONNECT,
            656,
            206,
            224,
            t("브리지 다시 연결", "Reconnect Bridge"),
        );
        self.label(
            491,
            LEFT,
            264,
            FULL,
            t("Windows Codex CLI", "Windows Codex CLI"),
        );
        self.edit(
            WINDOWS_VERSION,
            LEFT,
            298,
            148,
            t("빈칸은 최신 안정 버전", "Blank for latest stable"),
        );
        self.button(WINDOWS_CLI, 392, 295, 102, t("버전 확인", "Version"));
        self.button(WINDOWS_LOGIN, 506, 295, 138, t("CLI 로그인", "CLI sign in"));
        self.button(
            WINDOWS_UPDATE,
            656,
            295,
            224,
            t("CLI 설치 및 업데이트", "Install / update CLI"),
        );
        self.label(
            417,
            LEFT,
            358,
            FULL,
            t("다시 열 데스크톱 앱", "Apps to restart"),
        );
        self.check(CODEX, LEFT, 393, 192, "Codex Desktop");
        self.check(CLAUDE, 436, 393, 200, "Claude Desktop");
        self.button(
            RESTART,
            650,
            387,
            230,
            t("선택한 앱 다시 시작", "Restart selected apps"),
        );
        self.body(
            152,
            444,
            t(
                "열린 작업을 먼저 저장하세요. CLI는 새 세션에서 변경됩니다.",
                "Save open work first. Start a new CLI session for changes.",
            ),
        );
    }
    fn server(&mut self) {
        self.page = REMOTE;
        self.label(420, LEFT, 144, FULL, t("SSH 접속 주소", "SSH destination"));
        self.add(
            DEST,
            "COMBOBOX",
            "",
            [LEFT, 178, FULL, 240],
            WS_TABSTOP | WS_VSCROLL | (CBS_DROPDOWN | CBS_AUTOHSCROLL) as u32,
        );
        unsafe {
            SendMessageW(item(self.h, DEST), CB_LIMITTEXT, 256, 0);
            SendMessageW(
                item(self.h, DEST),
                CB_SETCUEBANNER,
                0,
                wide(t(
                    "등록한 별칭 또는 user@host",
                    "Configured alias or user@host",
                ))
                .as_ptr() as isize,
            );
        }
        self.body(
            444,
            225,
            t(
                "목록에서 .ssh/config의 Host 별칭을 선택하거나 사용자@서버주소를 직접 입력하세요.",
                "Select a Host alias from .ssh/config or type user@host.",
            ),
        );
        self.body(
            445,
            291,
            t(
                "SSH 키로 먼저 접속합니다. 암호가 필요한 경우에만 별도 입력창이 열립니다.",
                "OpenSSH tries your keys first. A password dialog opens only when required.",
            ),
        );
        self.button(
            SSH_CONNECT,
            LEFT,
            389,
            240,
            t("SSH 연결 확인", "Check SSH connection"),
        );
        self.button(
            RESUME_SETUP,
            488,
            389,
            230,
            t("확인한 서버로 이동", "Continue to server"),
        );

        self.page = PREPARE;
        self.label(423, LEFT, 143, FULL, t("설치 대상", "Installation target"));
        self.body(PREP_TARGET, 175, "");
        self.add(PREP_INFO, "STATIC", "", [LEFT, 234, FULL, 132], SS_NOPREFIX);
        self.button(
            EDIT_TARGET,
            LEFT,
            410,
            182,
            t("접속 정보 수정", "Edit SSH details"),
        );
        self.button(RECHECK, 426, 410, 170, t("다시 확인", "Check again"));
        self.button(
            PREP_INSTALL,
            608,
            410,
            272,
            t("설치 도구 설치", "Install management tools"),
        );

        self.page = PODS;
        self.label(POD_CAPTION, LEFT, 139, 296, "");
        self.button(TO_NETWORK, 539, 130, 160, t("연결 검사", "Check network"));
        self.button(REFRESH_PODS, 711, 130, 169, t("목록 갱신", "Refresh list"));
        self.add(
            POD,
            "LISTBOX",
            "",
            [LEFT, 177, FULL, 143],
            WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_HASSTRINGS | LBS_OWNERDRAWFIXED) as u32,
        );
        unsafe {
            SendMessageW(item(self.h, POD), LB_SETITEMHEIGHT, 0, scale(27) as isize);
        }
        self.button(211, LEFT, 330, 153, t("상태 확인", "Status"));
        self.button(213, 397, 330, 153, t("시작", "Start"));
        self.button(214, 562, 330, 153, t("중지", "Stop"));
        self.button(215, 727, 330, 153, t("다시 시작", "Restart"));
        self.button(
            TO_ISSUE,
            LEFT,
            379,
            210,
            t("연결 파일 발급", "Issue device file"),
        );
        self.button(
            TO_ACCESS,
            454,
            379,
            207,
            t("장치 및 로그인", "Devices and login"),
        );
        self.button(TO_MAINT, 673, 379, 207, t("구성 및 로그인", "Pod & login"));
        self.button(
            TO_NEW,
            LEFT,
            435,
            210,
            t("새 Pod 설치", "Install a new Pod"),
        );
        self.button(
            CHANGE_SERVER,
            454,
            435,
            207,
            t("접속 정보 수정", "Edit SSH details"),
        );

        self.button(TO_DELETE, 673, 435, 207, t("Pod 삭제…", "Delete Pod…"));

        self.page = NETWORK_PAGE;
        self.label(NET_PATH, LEFT, 130, FULL, "");
        self.label(NET_SERVICE, LEFT, 162, FULL, "");
        self.label(NET_ADMIN, LEFT, 192, FULL, "");
        self.label(NET_EXTERNAL, LEFT, 222, FULL, "");
        self.check(
            NET_CHECK_SERVICE,
            LEFT,
            252,
            305,
            t("일반 연결 허용", "Allow gateway"),
        );
        self.check(
            NET_CHECK_ADMIN,
            557,
            252,
            323,
            t("웹 화면 허용", "Allow web page"),
        );
        self.button(
            NET_ALLOW,
            LEFT,
            287,
            310,
            t("선택한 포트 허용…", "Allow selected ports…"),
        );
        self.button(
            NET_REVOKE,
            554,
            287,
            326,
            t("이 PC의 허용 규칙 취소…", "Remove this PC's rules…"),
        );
        self.button(
            NET_EGRESS,
            LEFT,
            335,
            310,
            t("Pod 외부 통신 설정", "Pod outbound access"),
        );
        self.button(
            NET_LIVE,
            554,
            335,
            326,
            t("실제 Codex 요청…", "Test Codex request…"),
        );
        self.body(NET_GUIDE, 384, "");
        self.button(NET_BACK, LEFT, 442, 128, t("Pod 목록", "My Pods"));
        self.button(NET_RETRY, 372, 442, 135, t("다시 검사", "Check again"));
        self.button(NET_ISSUE, 519, 442, 154, t("파일 발급", "Issue file"));
        self.button(
            QUICK_CONNECT,
            685,
            442,
            195,
            t("이 PC 바로 연결…", "Connect this PC…"),
        );

        self.page = OUTBOUND_PAGE;
        self.edit(PROXY_URL, LEFT, 232, FULL, "http://proxy.example.org:3128");
        self.button(
            PROXY_SAVE,
            LEFT,
            382,
            270,
            t("검사 후 적용…", "Test and apply…"),
        );
        self.button(
            PROXY_UNDO,
            540,
            382,
            270,
            t("이전 설정 복원…", "Restore previous settings…"),
        );
        self.label(OUT_SOURCE, LEFT, 132, FULL, "");
        self.label(OUT_STATE, LEFT, 165, FULL, "");
        self.body(OUT_DNS, 204, "");
        self.add(OUT_HTTPS, "STATIC", "", [LEFT, 254, FULL, 70], SS_NOPREFIX);
        self.body(OUT_NOTICE, 326, "");
        self.button(
            OUT_ALLOW,
            LEFT,
            382,
            190,
            t("현재 주소만 허용…", "Fixed rules…"),
        );
        self.button(
            OUT_AUTO,
            434,
            382,
            232,
            t("허용 및 자동 갱신…", "Allow and refresh…"),
        );
        self.button(
            OUT_REVOKE,
            678,
            382,
            202,
            t("외부 허용 취소…", "Revoke access…"),
        );
        self.button(
            OUT_BACK,
            LEFT,
            443,
            244,
            t("연결 검사로 돌아가기", "Back to connection check"),
        );
        self.button(OUT_RETRY, 488, 443, 152, t("다시 검사", "Check again"));
        self.button(
            OUT_AUTO_STOP,
            652,
            443,
            228,
            t("자동 갱신 끄기…", "Stop auto-refresh…"),
        );

        self.page = DELETE_PAGE;
        self.body(DELETE_DETAILS, 135, "");
        self.body(
            DELETE_IMPACT, 195,
            t(
                "이 Pod에 연결된 모든 기기의 접속이 끊깁니다.\r\n요청 종료 후 서비스와 자동 시작, 앱이 추가한 이 Pod의 허용 규칙을 제거합니다.",
                "All devices will lose access after current requests finish.\r\nRemoves the service, autostart and firewall rules this app added for this Pod.",
            ),
        );
        self.body(
            DELETE_STORAGE, 254,
            t(
                "로그인, 장치 정보, 설정과 사용 기록은 서버의 아래 폴더에 보관합니다.\r\n~/.local/share/caveman/deleted/",
                "Logins, devices, settings and usage history will be archived on the server.\r\n~/.local/share/caveman/deleted/",
            ),
        );
        self.check(
            DELETE_IMAGE,
            LEFT,
            305,
            FULL,
            t(
                "이 Pod만 사용하는 번들 이미지도 삭제 (다른 Pod·컨테이너가 쓰면 유지)",
                "Remove the bundled image if no other Pod or container uses it",
            ),
        );
        self.label(DELETE_LABEL, LEFT, 345, FULL, "");
        self.edit(
            DELETE_NAME,
            LEFT,
            374,
            FULL,
            t("Pod 이름을 그대로 입력", "Type the exact Pod name"),
        );
        self.button(DELETE_CANCEL, LEFT, 425, 207, t("취소", "Cancel"));
        self.button(
            DELETE_CONFIRM,
            633,
            425,
            247,
            t("보관 후 Pod 삭제", "Archive and delete Pod"),
        );

        self.page = NEW_POD;
        self.label(425, LEFT, 132, 300, t("새 Pod 이름", "New Pod name"));
        self.label(426, 560, 132, 320, t("서버 LAN IP", "Server LAN IP"));
        self.edit(POD_NAME, LEFT, 158, 310, t("예: lab", "Example: lab"));
        self.edit(BIND, 560, 158, 320, "192.168.1.10");
        self.label(
            GATEWAY_LABEL,
            LEFT,
            202,
            152,
            t("일반 포트", "Gateway port"),
        );
        self.edit(GATEWAY_PORT, LEFT, 228, 142, t("자동 선택", "Automatic"));
        self.label(427, 390, 202, 145, t("웹 포트", "Web port"));
        self.edit(ADMIN_PORT, 390, 228, 142, t("사용 안 함", "Disabled"));
        self.button(AUTO_ADMIN, 542, 225, 135, t("웹 자동", "Auto web"));
        self.check(
            PORT_FALLBACK,
            693,
            230,
            187,
            t("충돌 시 자동 변경", "Switch if busy"),
        );
        check(self.h, PORT_FALLBACK, true);
        self.label(428, LEFT, 272, FULL, t("서버 이미지", "Server image"));
        self.edit(
            INSTALL_IMAGE,
            LEFT,
            298,
            FULL,
            t(
                "비워 두면 ZIP에 포함된 서버 이미지를 사용합니다",
                "Leave blank to use the bundled server image",
            ),
        );
        self.check(
            FORWARD,
            LEFT,
            343,
            FULL,
            t(
                "각 기기에서 인증 전달  ·  해제 시 개인 Pod에서 Codex 로그인",
                "Forward app credentials to this server",
            ),
        );
        self.body(429,377,t("OpenCodex · Caveman · Codex CLI를 함께 설치합니다. 원본 웹을 쓰려면 웹 포트를 자동 선택하세요.","Includes OpenCodex, Caveman and Codex CLI. Choose Auto for web access."));
        self.button(BACK_NEW, LEFT, 429, 175, t("서버 목록", "Back to Pods"));
        self.button(
            REFRESH_NEW,
            418,
            429,
            200,
            t("목록 다시 확인", "Refresh list"),
        );
        self.button(
            212,
            636,
            429,
            244,
            t("Pod 설치 및 시작", "Install and start Pod"),
        );
    }

    fn devices(&mut self) {
        self.page = ISSUE_PAGE;
        self.label(430, LEFT, 137, 330, t("새 장치 ID", "New device ID"));
        self.label(
            431,
            610,
            137,
            270,
            t("이 PC의 브리지 포트", "Local bridge port"),
        );
        self.edit(
            ISSUE_DEVICE,
            LEFT,
            166,
            364,
            t(
                "영문, 숫자, 밑줄 또는 하이픈",
                "Letters, digits, underscore or hyphen",
            ),
        );
        self.edit(ISSUE_PORT, 610, 166, 270, "18788");
        self.label(
            432,
            LEFT,
            222,
            364,
            t(
                "Linux에 저장할 파일 경로",
                "Destination on the Linux server",
            ),
        );
        self.edit(ISSUE_PATH, LEFT, 251, 364, "/home/user/device.caveconn");
        self.label(
            455,
            610,
            222,
            270,
            t(
                "같은 사용자의 기존 장치 ID",
                "Same user's existing device ID",
            ),
        );
        self.edit(
            ISSUE_LINK,
            610,
            251,
            270,
            t("새 사용자는 비워 두세요", "Blank for a new user"),
        );
        self.label(
            433,
            LEFT,
            305,
            FULL,
            t("새 파일 암호 (선택 사항)", "New file password (optional)"),
        );
        self.edit(
            ISSUE_PASS,
            LEFT,
            334,
            344,
            t("가져올 때 사용할 암호", "Password for import"),
        );
        self.body(ISSUE_HINT, 375, "");
        self.check(
            ISSUE_ADMIN,
            596,
            336,
            284,
            t("원본 웹 편집 허용", "Allow web editing"),
        );
        self.button(BACK_ISSUE, LEFT, 426, 172, t("서버 목록", "Back to Pods"));
        self.button(
            UPDATE_ISSUER,
            416,
            426,
            210,
            t("발급 도구 업데이트", "Update issuer"),
        );
        self.button(
            ISSUE,
            638,
            426,
            242,
            t("암호화 파일 발급", "Issue encrypted file"),
        );

        self.page = TRANSFER;
        self.label(
            434,
            LEFT,
            148,
            FULL,
            t("서버에 저장한 파일", "File on the server"),
        );
        self.body(REMOTE_FILE, 183, "");
        self.body(435,254,t("이 PC에 저장하면 연결 화면이 열립니다. 암호를 정했다면 같은 암호를 입력하세요.","Save here to continue to the connection screen. Enter the same password if you set one."));
        self.button(
            DOWNLOAD,
            LEFT,
            332,
            276,
            t("이 PC에 저장…", "Save on this PC…"),
        );
        self.button(
            ISSUE_MORE,
            524,
            332,
            226,
            t("다른 장치 발급", "Issue another device"),
        );
        self.body(
            436,
            408,
            t(
                "다른 PC에서 사용할 경우 파일과 암호를 서로 다른 경로로 전달하세요.",
                "For a different PC, share the file and its password separately.",
            ),
        );

        self.page = ACCESS;
        self.label(437, LEFT, 140, FULL, t("장치 권한", "Device access"));
        self.edit(DEVICE, LEFT, 172, 277, t("취소할 장치 ID", "ID to revoke"));
        self.button(220, 522, 169, 167, t("장치 목록", "List devices"));
        self.button(221, 702, 169, 178, t("권한 취소", "Revoke access"));
        self.label(
            438,
            LEFT,
            265,
            FULL,
            t(
                "기기 코드 로그인이 제한될 때 · 브라우저 콜백",
                "Browser callback login · if device codes are unavailable",
            ),
        );
        self.button(222, LEFT, 300, 168, t("로그인 시작", "Start login"));
        self.edit(CALLBACK, 414, 303, 298, t("리디렉션 주소", "Redirect URL"));
        self.button(223, 724, 300, 156, t("콜백 전달", "Submit callback"));
        self.body(439,365,t("로그인 창을 열어 두고 브라우저의 localhost 리디렉션 주소 전체를 입력하세요.","Keep the login window open. Paste the full localhost redirect URL from the browser."));
        self.button(BACK_ACCESS, LEFT, 433, 180, t("서버 목록", "Back to Pods"));
    }
    fn extras(&mut self) {
        self.page = MAINTENANCE;
        self.label(
            440,
            LEFT,
            142,
            FULL,
            t(
                "동봉 버전 · OpenCodex 2.100.22 / Caveman 5.1.0 / Codex CLI 0.177.3",
                "Bundle · OpenCodex 2.100.22 / Caveman 5.1.0 / Codex CLI 0.177.3",
            ),
        );
        self.edit(
            IMAGE,
            LEFT,
            174,
            320,
            t(
                "기본값 · ZIP에 포함된 이미지",
                "Default · image from this ZIP",
            ),
        );
        self.button(216, 568, 171, 154, t("업데이트", "Update image"));
        self.button(217, 734, 171, 146, t("이전 이미지", "Previous image"));
        self.button(
            RESTORE_SNAPSHOT,
            LEFT,
            366,
            358,
            t(
                "고급 · 이미지와 데이터 전체 복원…",
                "Advanced · Restore image and data…",
            ),
        );
        self.label(
            441,
            LEFT,
            262,
            FULL,
            t("Linux 호스트의 Codex CLI", "Codex CLI on the Linux host"),
        );
        self.edit(VERSION, LEFT, 295, 256, "x.y.z");
        self.button(218, 500, 292, 181, t("버전 확인", "Check version"));
        self.button(219, 693, 292, 187, t("CLI 업데이트", "Update CLI"));
        self.button(BACK_MAINT, LEFT, 424, 180, t("서버 목록", "Back to Pods"));

        self.page = CLIENTS;
        self.label(PC_USER, LEFT, 132, FULL, "");
        self.label(
            443,
            LEFT,
            171,
            FULL,
            t(
                "대상 PC   ·   최근 연결을 선택하거나 SSH 주소를 입력하세요.",
                "Target PC   ·   Select a saved PC or enter an SSH address.",
            ),
        );
        self.add(
            PC_TARGET,
            "COMBOBOX",
            "",
            [LEFT, 201, 474, 240],
            WS_TABSTOP | WS_VSCROLL | (CBS_DROPDOWN | CBS_AUTOHSCROLL) as u32,
        );
        unsafe {
            SendMessageW(item(self.h, PC_TARGET), CB_LIMITTEXT, 260, 0);
            SendMessageW(
                item(self.h, PC_TARGET),
                CB_SETCUEBANNER,
                0,
                wide(t(
                    "user@host, SSH 별칭 또는 WSL 찾기",
                    "user@host, SSH alias or Find WSL",
                ))
                .as_ptr() as isize,
            );
        }
        self.button(SCAN, 718, 196, 162, t("WSL 찾기", "Find WSL"));
        self.button(
            PC_INSTALL,
            LEFT,
            247,
            205,
            t("설치 및 연결", "Install and link"),
        );
        self.button(PC_STATUS, 449, 247, 137, t("상태 확인", "Check status"));
        self.button(PC_APPLY, 598, 247, 135, t("연결 켜기", "Connect"));
        self.button(PC_RESTORE, 745, 247, 135, t("연결 끄기", "Disconnect"));
        self.label(
            486,
            LEFT,
            310,
            FULL,
            t(
                "Codex CLI 업데이트 및 모델 동기화",
                "Codex CLI and model sync",
            ),
        );
        self.edit(
            PC_VERSION,
            LEFT,
            345,
            267,
            t("빈칸은 최신 안정 버전", "Blank for latest stable"),
        );
        self.button(PC_UPDATE, 511, 342, 179, t("CLI 업데이트", "Update CLI"));
        self.button(PC_SYNC, 702, 342, 178, t("모델 갱신", "Sync catalog"));
        self.edit(
            PC_MODEL,
            LEFT,
            396,
            410,
            t("응답 검사에 사용할 모델 ID", "Model ID for a live check"),
        );
        self.button(
            PC_PROBE,
            655,
            393,
            225,
            t("실제 응답 검사…", "Test response…"),
        );
        self.button(
            PC_COMPRESS,
            LEFT,
            441,
            199,
            t("압축 켜기", "Enable compression"),
        );
        self.button(
            PC_DIRECT,
            443,
            441,
            215,
            t("압축 끄기", "Disable compression"),
        );
        self.button(PC_LOGIN, 670, 441, 210, t("CLI 로그인", "CLI sign in"));
    }
}
fn nav_for(page: i32) -> i32 {
    match page {
        CONNECT | DASH => LOCAL,
        MODEL_EDITOR => PERSONAL,
        PREPARE => REMOTE,
        MAINTENANCE | SHARED_PAGE => POD_HUB,
        NEW_POD | ACCESS | DELETE_PAGE | NETWORK_PAGE | OUTBOUND_PAGE | ISSUE_PAGE | TRANSFER => {
            PODS
        }
        _ => page,
    }
}
pub(super) fn present(h: HWND, page: i32) {
    let (title, description, focus) = match page {
        CONNECT => (
            t("이 PC 연결", "Connect this PC"),
            t(
                "연결 파일이 있으면 선택하세요. 서버가 없으면 SSH로 준비할 수 있습니다.",
                "Choose a connection file or set up your own server over SSH.",
            ),
            PICK,
        ),
        DASH => (
            t("이 PC", "This PC"),
            t(
                "이 PC의 모든 앱이 같은 서버를 사용합니다.",
                "All apps on this PC share the active server.",
            ),
            PRIMARY,
        ),
        PERSONAL => (
            t("모델 및 동기화", "Models & sync"),
            t(
                "원본 OpenCodex에서 모델 사용 여부와 컨텍스트를 조절하고 내 기기에 반영합니다.",
                "Manage models and context in OpenCodex, then sync your devices.",
            ),
            WEB_OPEN,
        ),
        SAVED => (
            t("저장된 연결", "Saved connections"),
            t(
                "서버를 전환하면 감지된 모든 앱에 적용됩니다. 삭제는 이 PC에만 적용됩니다.",
                "Switching affects all detected apps. Removing a profile affects this PC only.",
            ),
            PROFILES,
        ),
        APPS => (
            t("앱별 설정", "Manage apps"),
            t(
                "연결 설정을 변경한 뒤 필요한 앱만 다시 열 수 있습니다.",
                "After changing connection settings, reopen only the apps you need.",
            ),
            APPLY,
        ),
        REMOTE => (
            t("서버 준비", "Set up a server"),
            t(
                "1 / 4     SSH로 로그인한 계정의 Pod를 설치하고 관리합니다.",
                "1 / 4     Manage Pods belonging to the SSH login.",
            ),
            DEST,
        ),
        PREPARE => (
            t("Linux 설치 도구", "Linux tools"),
            t(
                "2 / 4     설치 도구를 준비한 뒤 내 Pod를 확인합니다.",
                "2 / 4     Prepare management tools, then check your server instances (Pods).",
            ),
            RECHECK,
        ),
        PODS => (t("내 Pod", "My Pods"), "", POD),
        OUTBOUND_PAGE => (
            t("Pod 외부 통신", "Pod outbound access"),
            "",
            lan::render_outbound(h),
        ),
        NETWORK_PAGE => {
            let focus = lan::render(h);
            (
                t("연결 및 방화벽 검사", "Connection and firewall"),
                "",
                focus,
            )
        }
        DELETE_PAGE => {
            let name = setup::name(h);
            let details = setup::current(h)
                .map(|pod| {
                    format!(
                        "{}    ·    {}\r\n{}",
                        pod.name,
                        pod.status(),
                        pod.endpoint()
                    )
                })
                .unwrap_or_default();
            set(h, DELETE_DETAILS, &details);
            set(
                h,
                DELETE_LABEL,
                &format!("{}    {name}", t("삭제할 Pod 이름", "Pod name to confirm")),
            );
            (t("Pod 삭제", "Delete Pod"), "", DELETE_NAME)
        }
        NEW_POD if setup::count() == Some(0) => (
            t("첫 서버 만들기", "Create your first server"),
            "",
            POD_NAME,
        ),
        NEW_POD => (t("새 Pod 설치", "Install a new Pod"), "", POD_NAME),
        ISSUE_PAGE => (t("연결 파일 발급", "Issue a device file"), "", ISSUE_DEVICE),
        TRANSFER => (
            t("장치 파일 준비 완료", "Device file ready"),
            t(
                "이 PC에 저장하거나 다른 PC에 전달할 수 있습니다.",
                "Save the file on this PC or deliver it to another device.",
            ),
            DOWNLOAD,
        ),
        MODEL_EDITOR => (
            t("기본 모델 및 동기화", "Model & device sync"),
            t(
                "같은 사용자로 등록한 기기에만 적용합니다. 컨텍스트 크기와 추론 설정은 원본 OpenCodex에서 변경하세요.",
                "Only your devices receive this selection. Set context and reasoning in OpenCodex.",
            ),
            CHOOSE_MODEL,
        ),
        POD_HUB => (
            t("Pod 구성 및 업데이트", "Pod and updates"),
            "",
            SHOW_COMPONENTS,
        ),
        SHARED_PAGE => (
            t("공유 로컬 모델 연결", "Connect shared model"),
            "",
            SHARED_URL,
        ),
        ACCESS => (t("장치 및 로그인", "Devices and login"), "", 220),
        MAINTENANCE => (t("서버 업데이트", "Server updates"), "", IMAGE),
        _ => {
            let live = desktop::current();
            let current = live.account.as_ref();
            set(
                h,
                PC_USER,
                &current
                    .as_ref()
                    .map(|p| format!("{}    ·    {}", p.name, p.url))
                    .unwrap_or_else(|| {
                        t(
                            "‘이 PC’에서 먼저 장치를 연결하세요.",
                            "Connect your device under Connection first.",
                        )
                        .into()
                    }),
            );
            (
                t("원격 PC", "Remote PC"),
                t(
                    "현재 사용자의 WSL 또는 Linux PC 한 대를 선택해 관리합니다.",
                    "Choose one WSL or Linux target for the current user.",
                ),
                PC_TARGET,
            )
        }
    };
    PAGE.store(page, Ordering::Relaxed);
    set(h, HEADER, title);
    if description.is_empty() {
        let account = text(h, PREP_TARGET);
        let context = match page {
            PODS => {
                let count = setup::count().unwrap_or_default();
                set(
                    h,
                    POD_CAPTION,
                    t(
                        &format!("내 Pod    ·    {count}개"),
                        &format!("Server instances (Pods)    ·    {count}"),
                    ),
                );
                format!("3 / 4     {account}")
            }
            NEW_POD => {
                let first = setup::count() == Some(0);
                set(
                    h,
                    BACK_NEW,
                    if first {
                        t("SSH 주소 변경", "Edit SSH address")
                    } else {
                        t("서버 목록", "Back to Pods")
                    },
                );
                if first {
                    let detail = t(
                        "설치 도구 준비됨    ·    이 계정에 등록된 v2 서버 0개",
                        "Management tools ready    ·    0 v2 servers for this account",
                    );
                    format!("3 / 4     {account}\r\n{detail}")
                } else {
                    format!("3 / 4     {account}")
                }
            }
            ISSUE_PAGE => format!("4 / 4     {account}    ·    {}", setup::name(h)),
            _ => format!("{account}    ·    {}", setup::name(h)),
        };
        set(h, DESCRIPTION, &context);
    } else {
        set(h, DESCRIPTION, description)
    }
    if surface::active() {
        return;
    }
    let proxy = page == OUTBOUND_PAGE && lan::proxy(h).is_some();
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            let group = GetWindowLongPtrW(child, GWLP_USERDATA) as i32;
            if group != 0 {
                let show = group == page
                    && match GetDlgCtrlID(child) {
                        UPDATE_ISSUER => setup::legacy_issuer(),
                        PROXY_URL | PROXY_SAVE | PROXY_UNDO => proxy && IsWindowEnabled(child) != 0,
                        OUT_DNS | OUT_HTTPS | OUT_ALLOW | OUT_AUTO | OUT_REVOKE | OUT_AUTO_STOP => {
                            !proxy
                        }
                        _ => true,
                    };
                ShowWindow(child, if show { SW_SHOWNA } else { SW_HIDE });
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        for id in NAV {
            InvalidateRect(item(h, id), null(), 1);
        }
        if IsWindowEnabled(item(h, focus)) != 0 {
            SetFocus(item(h, focus));
        }
    }
}

fn draw_row(draw: &DRAWITEMSTRUCT) {
    let dc = draw.hDC;
    let selected = draw.itemState & ODS_SELECTED != 0;
    let rect = draw.rcItem;
    unsafe {
        let old = SaveDC(dc);
        SetDCBrushColor(dc, if selected { SELECTED } else { PAPER });
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
        if let Some(pod) = setup::pod_at(draw.itemID as usize) {
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, SendMessageW(draw.hwndItem, WM_GETFONT, 0, 0) as _);
            let right = rect.right - scale(9);
            let endpoint = right - scale(233);
            let state = endpoint - scale(95);
            for (left, right, value, color) in [
                (
                    rect.left + scale(10),
                    state - scale(6),
                    pod.name.clone(),
                    INK,
                ),
                (
                    state,
                    endpoint - scale(6),
                    pod.status().into(),
                    if pod.active { BRAND } else { MUTED },
                ),
                (endpoint, right, pod.endpoint(), MUTED),
            ] {
                let mut col = RECT {
                    left,
                    right,
                    ..rect
                };
                SetTextColor(dc, color);
                DrawTextW(
                    dc,
                    wide(value).as_ptr(),
                    -1,
                    &mut col,
                    DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
            }
        }
        if draw.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(dc, &rect);
        }
        RestoreDC(dc, old);
    }
}

pub(super) fn draw(h: HWND, draw: &DRAWITEMSTRUCT) {
    let id = draw.CtlID as i32;
    if id == POD {
        draw_row(draw);
        return;
    }
    let nav = NAV.contains(&id);
    let side = nav || matches!(id, LANG | RELEASES);
    let current = nav && nav_for(PAGE.load(Ordering::Relaxed)) == id;
    let primary = matches!(
        id,
        IMPORT
            | PRIMARY
            | WEB_OPEN
            | SSH_CONNECT
            | PREP_INSTALL
            | ISSUE
            | DOWNLOAD
            | 212
            | RESTART
            | ACTIVATE
            | APPLY
            | OUT_ALLOW
            | NET_ALLOW
            | QUICK_CONNECT
            | PC_INSTALL
            | SHARED_ADD
            | MODEL_SAVE
            | TO_MODELS
            | HUB_LOGIN
    ) || (matches!(id, 213 | TO_ISSUE)
        && setup::current(h).is_some_and(|p| p.active == (id == TO_ISSUE)));
    let danger = matches!(
        id,
        REMOVE | 221 | 214 | TO_DELETE | DELETE_CONFIRM | NET_REVOKE | OUT_REVOKE
    );
    let (fill, outline, fg) = if draw.itemState & ODS_DISABLED != 0 {
        (SIDE, SIDE, MUTED)
    } else if draw.itemState & ODS_SELECTED != 0 {
        (INK, INK, PAPER)
    } else if current {
        (SELECTED, SELECTED, BRAND)
    } else if id == DELETE_CONFIRM {
        (WARNING, WARNING, PAPER)
    } else if side {
        (SIDE, SIDE, INK)
    } else if primary {
        (BRAND, BRAND, PAPER)
    } else {
        (PAPER, LINE, if danger { WARNING } else { INK })
    };
    let dc = draw.hDC;
    let mut r = draw.rcItem;
    unsafe {
        let old = SaveDC(dc);
        SetDCBrushColor(dc, if side { SIDE } else { PAPER });
        let brush = GetStockObject(DC_BRUSH);
        FillRect(dc, &r, brush);
        SelectObject(dc, brush);
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, outline);
        SetDCBrushColor(dc, fill);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, scale(12), scale(12));
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, fg);
        SelectObject(dc, SendMessageW(draw.hwndItem, WM_GETFONT, 0, 0) as _);
        let flags = if side {
            r.left += scale(14);
            DT_LEFT
        } else {
            DT_CENTER
        };
        DrawTextW(
            dc,
            wide(text(h, id)).as_ptr(),
            -1,
            &mut r,
            flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        if draw.itemState & ODS_FOCUS != 0 {
            r = draw.rcItem;
            InflateRect(&mut r, -scale(4), -scale(4));
            DrawFocusRect(dc, &r);
        }
        RestoreDC(dc, old);
    }
}

pub(super) fn background(h: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(h, &mut paint);
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, PAPER);
        FillRect(dc, &r, brush);
        r.right = scale(RAIL);
        SetDCBrushColor(dc, SIDE);
        FillRect(dc, &r, brush);
        let rule = RECT {
            left: scale(LEFT),
            top: scale(493),
            right: scale(LEFT + FULL),
            bottom: scale(493) + 1,
        };
        SetDCBrushColor(dc, LINE);
        FillRect(dc, &rule, brush);
        EndPaint(h, &paint);
    }
}
pub(super) fn color(dc: HDC, child: HWND) -> LRESULT {
    unsafe {
        let id = GetDlgCtrlID(child);
        let bg = if matches!(id, TITLE | STATE | 40 | 41) {
            SIDE
        } else {
            PAPER
        };
        let fg = match id {
            NOTICE if FAILED.load(Ordering::Relaxed) => WARNING,
            NOTICE | STATE => BRAND,
            DESCRIPTION | ISSUE_HINT | 40 | 41 | 135 | 150..=152 | 422 | 429 | 435 | 436 | 439 => {
                MUTED
            }
            _ => INK,
        };
        SetTextColor(dc, fg);
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        GetStockObject(DC_BRUSH) as _
    }
}
