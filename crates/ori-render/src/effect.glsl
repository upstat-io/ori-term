#version 450 core
// What effects are given under the names that Shadertoy and Ghostty have for it. Rows are
// counted from the top. The order of these is that of `Given`.
layout(set = 0, binding = 0, std140) uniform Given {
    vec3 iResolution;
    float iTime;
    float iTimeDelta;
    float iFrameRate;
    int iFrame;
    int iFocus;
    vec4 iMouse;
    vec4 iDate;
    vec4 iCurrentCursor;
    vec4 iPreviousCursor;
    vec4 iCurrentCursorColor;
    vec4 iPreviousCursorColor;
    int iCurrentCursorStyle;
    int iPreviousCursorStyle;
    int iCursorVisible;
    float iTimeCursorChange;
    float iTimeFocus;
    float ori_solid;
    vec3 iBackgroundColor;
    vec3 iForegroundColor;
    vec3 iCursorColor;
    vec3 iCursorText;
    vec3 iSelectionForegroundColor;
    vec3 iSelectionBackgroundColor;
    vec3 iChannelResolution[4];
    vec3 iPalette[256];
};
layout(set = 0, binding = 1) uniform texture2D ori_screen;
layout(set = 0, binding = 2) uniform sampler ori_smooth;
layout(location = 0) out vec4 ori_color;
#define iChannel0 sampler2D(ori_screen, ori_smooth)
#define texture2D texture
#define CURSORSTYLE_BLOCK 0
#define CURSORSTYLE_BLOCK_HOLLOW 1
#define CURSORSTYLE_BAR 2
#define CURSORSTYLE_UNDERLINE 3
#define CURSORSTYLE_LOCK 4
