#define _GNU_SOURCE
#include <dlfcn.h>
#include <poll.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef void *EGLDisplay;
typedef void *EGLConfig;
typedef void *EGLContext;
typedef void *EGLSurface;
typedef unsigned int EGLBoolean;
typedef unsigned int EGLenum;
typedef int32_t EGLint;
typedef intptr_t EGLNativeDisplayType;
typedef uintptr_t EGLNativeWindowType;

#define EGL_FALSE 0
#define EGL_NONE 0x3038
#define EGL_DEFAULT_DISPLAY ((EGLNativeDisplayType)0)
#define EGL_NO_DISPLAY ((EGLDisplay)0)
#define EGL_NO_CONTEXT ((EGLContext)0)
#define EGL_NO_SURFACE ((EGLSurface)0)
#define EGL_OPENGL_API 0x30A2
#define EGL_OPENGL_ES_API 0x30A0
#define EGL_RENDERABLE_TYPE 0x3040
#define EGL_OPENGL_BIT 0x0008
#define EGL_OPENGL_ES2_BIT 0x0004
#define EGL_SURFACE_TYPE 0x3033
#define EGL_WINDOW_BIT 0x0004
#define EGL_RED_SIZE 0x3024
#define EGL_GREEN_SIZE 0x3023
#define EGL_BLUE_SIZE 0x3022
#define EGL_ALPHA_SIZE 0x3021
#define EGL_CONTEXT_CLIENT_VERSION 0x3098
#define EGL_CONTEXT_MAJOR_VERSION 0x3098
#define EGL_CONTEXT_MINOR_VERSION 0x30FB
#define EGL_PLATFORM_WAYLAND_KHR 0x31D8

#define GL_VERSION 0x1F02
#define GL_RENDERER 0x1F01
#define GL_FALSE 0
#define GL_TRUE 1
#define GL_ZERO 0
#define GL_ONE 1
#define GL_TRIANGLES 0x0004
#define GL_SCISSOR_TEST 0x0C11
#define GL_BLEND 0x0BE2
#define GL_DEPTH_TEST 0x0B71
#define GL_CULL_FACE 0x0B44
#define GL_STENCIL_TEST 0x0B90
#define GL_COLOR_BUFFER_BIT 0x00004000
#define GL_CONSTANT_ALPHA 0x8003
#define GL_FUNC_ADD 0x8006
#define GL_FLOAT 0x1406
#define GL_ARRAY_BUFFER 0x8892
#define GL_STATIC_DRAW 0x88E4
#define GL_FRAGMENT_SHADER 0x8B30
#define GL_VERTEX_SHADER 0x8B31
#define GL_COMPILE_STATUS 0x8B81
#define GL_LINK_STATUS 0x8B82
#define GL_TEXTURE_2D 0x0DE1
#define GL_TEXTURE0 0x84C0
#define GL_RGBA 0x1908
#define GL_UNSIGNED_BYTE 0x1401
#define GL_TEXTURE_MIN_FILTER 0x2801
#define GL_TEXTURE_MAG_FILTER 0x2800
#define GL_TEXTURE_WRAP_S 0x2802
#define GL_TEXTURE_WRAP_T 0x2803
#define GL_LINEAR 0x2601
#define GL_CLAMP_TO_EDGE 0x812F
#define GL_UNPACK_ALIGNMENT 0x0CF5

typedef void *(*wl_egl_window_create_t)(void *surface, int width, int height);
typedef void (*wl_egl_window_resize_t)(void *egl_window, int width, int height, int dx, int dy);
typedef void (*wl_egl_window_destroy_t)(void *egl_window);

typedef EGLDisplay (*eglGetDisplay_t)(EGLNativeDisplayType);
typedef EGLDisplay (*eglGetPlatformDisplay_t)(EGLenum, void *, const EGLint *);
typedef EGLBoolean (*eglInitialize_t)(EGLDisplay, EGLint *, EGLint *);
typedef EGLBoolean (*eglBindAPI_t)(EGLenum);
typedef EGLBoolean (*eglChooseConfig_t)(EGLDisplay, const EGLint *, EGLConfig *, EGLint, EGLint *);
typedef EGLContext (*eglCreateContext_t)(EGLDisplay, EGLConfig, EGLContext, const EGLint *);
typedef EGLSurface (*eglCreateWindowSurface_t)(EGLDisplay, EGLConfig, EGLNativeWindowType, const EGLint *);
typedef EGLBoolean (*eglMakeCurrent_t)(EGLDisplay, EGLSurface, EGLSurface, EGLContext);
typedef EGLBoolean (*eglSwapBuffers_t)(EGLDisplay, EGLSurface);
typedef EGLBoolean (*eglSwapInterval_t)(EGLDisplay, EGLint);
typedef EGLBoolean (*eglDestroySurface_t)(EGLDisplay, EGLSurface);
typedef EGLBoolean (*eglDestroyContext_t)(EGLDisplay, EGLContext);
typedef EGLBoolean (*eglTerminate_t)(EGLDisplay);
typedef void *(*eglGetProcAddress_t)(const char *);

typedef void (*glEnable_t)(unsigned int);
typedef void (*glDisable_t)(unsigned int);
typedef void (*glScissor_t)(int, int, int, int);
typedef void (*glViewport_t)(int, int, int, int);
typedef void (*glClearColor_t)(float, float, float, float);
typedef void (*glClear_t)(unsigned int);
typedef void (*glColorMask_t)(unsigned char, unsigned char, unsigned char, unsigned char);
typedef void (*glBlendColor_t)(float, float, float, float);
typedef void (*glBlendEquation_t)(unsigned int);
typedef void (*glBlendFuncSeparate_t)(unsigned int, unsigned int, unsigned int, unsigned int);
typedef const unsigned char *(*glGetString_t)(unsigned int);

typedef unsigned int (*glCreateShader_t)(unsigned int);
typedef void (*glShaderSource_t)(unsigned int, int, const char *const *, const int *);
typedef void (*glCompileShader_t)(unsigned int);
typedef void (*glGetShaderiv_t)(unsigned int, unsigned int, int *);
typedef void (*glDeleteShader_t)(unsigned int);
typedef unsigned int (*glCreateProgram_t)(void);
typedef void (*glAttachShader_t)(unsigned int, unsigned int);
typedef void (*glBindAttribLocation_t)(unsigned int, unsigned int, const char *);
typedef void (*glLinkProgram_t)(unsigned int);
typedef void (*glGetProgramiv_t)(unsigned int, unsigned int, int *);
typedef void (*glUseProgram_t)(unsigned int);
typedef void (*glDeleteProgram_t)(unsigned int);
typedef void (*glGenBuffers_t)(int, unsigned int *);
typedef void (*glBindBuffer_t)(unsigned int, unsigned int);
typedef void (*glBufferData_t)(unsigned int, ptrdiff_t, const void *, unsigned int);
typedef void (*glDeleteBuffers_t)(int, const unsigned int *);
typedef void (*glGenVertexArrays_t)(int, unsigned int *);
typedef void (*glBindVertexArray_t)(unsigned int);
typedef void (*glDeleteVertexArrays_t)(int, const unsigned int *);
typedef void (*glEnableVertexAttribArray_t)(unsigned int);
typedef void (*glDisableVertexAttribArray_t)(unsigned int);
typedef void (*glVertexAttribPointer_t)(unsigned int, int, unsigned int, unsigned char, int, const void *);
typedef void (*glDrawArrays_t)(unsigned int, int, int);
typedef int (*glGetUniformLocation_t)(unsigned int, const char *);
typedef void (*glUniform1i_t)(int, int);
typedef void (*glGenTextures_t)(int, unsigned int *);
typedef void (*glDeleteTextures_t)(int, const unsigned int *);
typedef void (*glActiveTexture_t)(unsigned int);
typedef void (*glBindTexture_t)(unsigned int, unsigned int);
typedef void (*glTexParameteri_t)(unsigned int, unsigned int, int);
typedef void (*glPixelStorei_t)(unsigned int, int);
typedef void (*glTexImage2D_t)(unsigned int, int, int, int, int, int, unsigned int, unsigned int, const void *);
typedef void (*glTexSubImage2D_t)(unsigned int, int, int, int, int, int, unsigned int, unsigned int, const void *);

struct SparkPipEgl {
    void *lib_wl_egl;
    void *lib_egl;
    void *lib_gl;
    wl_egl_window_resize_t wl_resize;
    wl_egl_window_destroy_t wl_destroy;
    eglMakeCurrent_t make_current;
    eglSwapBuffers_t swap_buffers;
    eglDestroySurface_t destroy_surface;
    eglDestroyContext_t destroy_context;
    eglTerminate_t terminate;
    eglGetProcAddress_t get_proc;
    glEnable_t gl_enable;
    glDisable_t gl_disable;
    glScissor_t gl_scissor;
    glViewport_t gl_viewport;
    glClearColor_t gl_clear_color;
    glClear_t gl_clear;
    glColorMask_t gl_color_mask;
    glBlendColor_t gl_blend_color;
    glBlendEquation_t gl_blend_equation;
    glBlendFuncSeparate_t gl_blend_func_separate;
    glUseProgram_t gl_use_program;
    glDeleteProgram_t gl_delete_program;
    glBindBuffer_t gl_bind_buffer;
    glDeleteBuffers_t gl_delete_buffers;
    glGenVertexArrays_t gl_gen_vaos;
    glBindVertexArray_t gl_bind_vao;
    glDeleteVertexArrays_t gl_delete_vaos;
    glEnableVertexAttribArray_t gl_enable_attrib;
    glDisableVertexAttribArray_t gl_disable_attrib;
    glVertexAttribPointer_t gl_attrib_pointer;
    glDrawArrays_t gl_draw_arrays;
    glUniform1i_t gl_uniform_1i;
    glDeleteTextures_t gl_delete_textures;
    glActiveTexture_t gl_active_texture;
    glBindTexture_t gl_bind_texture;
    glPixelStorei_t gl_pixel_store_i;
    glTexImage2D_t gl_tex_image_2d;
    glTexSubImage2D_t gl_tex_sub_image_2d;
    unsigned int alpha_prog;
    unsigned int alpha_vbo;
    unsigned int alpha_vao;
    unsigned int rgba_prog;
    unsigned int rgba_vbo;
    unsigned int rgba_vao;
    unsigned int rgba_tex;
    int rgba_uni_tex;
    int rgba_tex_w;
    int rgba_tex_h;
    int has_alpha;
    void *wl_window;
    EGLDisplay display;
    EGLContext context;
    EGLSurface surface;
    int width;
    int height;
};

static eglGetProcAddress_t g_last_get_proc = NULL;
static void *g_last_lib_gl = NULL;

void *spark_pip_egl_get_proc(const char *name) {
    if (!name) {
        return NULL;
    }
    void *p = NULL;
    if (g_last_get_proc) {
        p = g_last_get_proc(name);
    }
    if (!p && g_last_lib_gl) {
        p = dlsym(g_last_lib_gl, name);
    }
    if (!p) {
        p = dlsym(RTLD_DEFAULT, name);
    }
    return p;
}

int spark_pip_poll_fd(int fd, int timeout_ms) {
    if (fd < 0) {
        return 0;
    }
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = POLLIN;
    pfd.revents = 0;
    return poll(&pfd, 1, timeout_ms);
}

static void init_alpha_pass(struct SparkPipEgl *h, int use_gles) {
    glCreateShader_t create_shader = (glCreateShader_t)spark_pip_egl_get_proc("glCreateShader");
    glShaderSource_t shader_source = (glShaderSource_t)spark_pip_egl_get_proc("glShaderSource");
    glCompileShader_t compile_shader = (glCompileShader_t)spark_pip_egl_get_proc("glCompileShader");
    glGetShaderiv_t get_shader_iv = (glGetShaderiv_t)spark_pip_egl_get_proc("glGetShaderiv");
    glDeleteShader_t delete_shader = (glDeleteShader_t)spark_pip_egl_get_proc("glDeleteShader");
    glCreateProgram_t create_program = (glCreateProgram_t)spark_pip_egl_get_proc("glCreateProgram");
    glAttachShader_t attach_shader = (glAttachShader_t)spark_pip_egl_get_proc("glAttachShader");
    glBindAttribLocation_t bind_attrib = (glBindAttribLocation_t)spark_pip_egl_get_proc("glBindAttribLocation");
    glLinkProgram_t link_program = (glLinkProgram_t)spark_pip_egl_get_proc("glLinkProgram");
    glGetProgramiv_t get_program_iv = (glGetProgramiv_t)spark_pip_egl_get_proc("glGetProgramiv");
    glGenBuffers_t gen_buffers = (glGenBuffers_t)spark_pip_egl_get_proc("glGenBuffers");
    glBufferData_t buffer_data = (glBufferData_t)spark_pip_egl_get_proc("glBufferData");

    if (!create_shader || !shader_source || !compile_shader || !get_shader_iv ||
        !delete_shader || !create_program || !attach_shader || !bind_attrib ||
        !link_program || !get_program_iv || !gen_buffers || !buffer_data ||
        !h->gl_use_program || !h->gl_delete_program || !h->gl_bind_buffer ||
        !h->gl_delete_buffers || !h->gl_enable_attrib || !h->gl_disable_attrib ||
        !h->gl_attrib_pointer || !h->gl_draw_arrays || !h->gl_blend_color ||
        !h->gl_blend_func_separate || !h->gl_color_mask || !h->gl_viewport) {
        return;
    }

    const char *vs_gl =
        "#version 330 core\n"
        "in vec2 pos;\n"
        "void main() { gl_Position = vec4(pos, 0.0, 1.0); }\n";
    const char *fs_gl =
        "#version 330 core\n"
        "out vec4 frag_color;\n"
        "void main() { frag_color = vec4(0.0, 0.0, 0.0, 1.0); }\n";
    const char *vs_gles =
        "#version 100\n"
        "attribute vec2 pos;\n"
        "void main() { gl_Position = vec4(pos, 0.0, 1.0); }\n";
    const char *fs_gles =
        "#version 100\n"
        "precision mediump float;\n"
        "void main() { gl_FragColor = vec4(0.0, 0.0, 0.0, 1.0); }\n";

    const char *vs_src = use_gles ? vs_gles : vs_gl;
    const char *fs_src = use_gles ? fs_gles : fs_gl;

    unsigned int vs = create_shader(GL_VERTEX_SHADER);
    shader_source(vs, 1, &vs_src, NULL);
    compile_shader(vs);
    int ok = 0;
    get_shader_iv(vs, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        delete_shader(vs);
        return;
    }

    unsigned int fs = create_shader(GL_FRAGMENT_SHADER);
    shader_source(fs, 1, &fs_src, NULL);
    compile_shader(fs);
    ok = 0;
    get_shader_iv(fs, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        delete_shader(vs);
        delete_shader(fs);
        return;
    }

    unsigned int prog = create_program();
    attach_shader(prog, vs);
    attach_shader(prog, fs);
    bind_attrib(prog, 0, "pos");
    link_program(prog);
    delete_shader(vs);
    delete_shader(fs);

    ok = 0;
    get_program_iv(prog, GL_LINK_STATUS, &ok);
    if (!ok) {
        h->gl_delete_program(prog);
        return;
    }

    static const float tri_verts[6] = {
        -1.0f, -1.0f,
         3.0f, -1.0f,
        -1.0f,  3.0f
    };

    if (h->gl_gen_vaos && h->gl_bind_vao) {
        h->gl_gen_vaos(1, &h->alpha_vao);
        h->gl_bind_vao(h->alpha_vao);
    }
    gen_buffers(1, &h->alpha_vbo);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, h->alpha_vbo);
    buffer_data(GL_ARRAY_BUFFER, (ptrdiff_t)sizeof(tri_verts), tri_verts, GL_STATIC_DRAW);
    h->gl_enable_attrib(0);
    h->gl_attrib_pointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
    h->gl_disable_attrib(0);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, 0);
    if (h->gl_bind_vao) {
        h->gl_bind_vao(0);
    }

    h->alpha_prog = prog;
}

static void init_rgba_pass(struct SparkPipEgl *h, int use_gles) {
    glCreateShader_t create_shader = (glCreateShader_t)spark_pip_egl_get_proc("glCreateShader");
    glShaderSource_t shader_source = (glShaderSource_t)spark_pip_egl_get_proc("glShaderSource");
    glCompileShader_t compile_shader = (glCompileShader_t)spark_pip_egl_get_proc("glCompileShader");
    glGetShaderiv_t get_shader_iv = (glGetShaderiv_t)spark_pip_egl_get_proc("glGetShaderiv");
    glDeleteShader_t delete_shader = (glDeleteShader_t)spark_pip_egl_get_proc("glDeleteShader");
    glCreateProgram_t create_program = (glCreateProgram_t)spark_pip_egl_get_proc("glCreateProgram");
    glAttachShader_t attach_shader = (glAttachShader_t)spark_pip_egl_get_proc("glAttachShader");
    glBindAttribLocation_t bind_attrib = (glBindAttribLocation_t)spark_pip_egl_get_proc("glBindAttribLocation");
    glLinkProgram_t link_program = (glLinkProgram_t)spark_pip_egl_get_proc("glLinkProgram");
    glGetProgramiv_t get_program_iv = (glGetProgramiv_t)spark_pip_egl_get_proc("glGetProgramiv");
    glGetUniformLocation_t get_uniform_loc = (glGetUniformLocation_t)spark_pip_egl_get_proc("glGetUniformLocation");
    glGenBuffers_t gen_buffers = (glGenBuffers_t)spark_pip_egl_get_proc("glGenBuffers");
    glBufferData_t buffer_data = (glBufferData_t)spark_pip_egl_get_proc("glBufferData");
    glGenTextures_t gen_textures = (glGenTextures_t)spark_pip_egl_get_proc("glGenTextures");
    glTexParameteri_t tex_param_i = (glTexParameteri_t)spark_pip_egl_get_proc("glTexParameteri");

    if (!create_shader || !shader_source || !compile_shader || !get_shader_iv ||
        !delete_shader || !create_program || !attach_shader || !bind_attrib ||
        !link_program || !get_program_iv || !get_uniform_loc || !gen_buffers ||
        !buffer_data || !gen_textures || !tex_param_i ||
        !h->gl_use_program || !h->gl_delete_program || !h->gl_bind_buffer ||
        !h->gl_delete_buffers || !h->gl_enable_attrib || !h->gl_disable_attrib ||
        !h->gl_attrib_pointer || !h->gl_draw_arrays || !h->gl_uniform_1i ||
        !h->gl_delete_textures || !h->gl_active_texture || !h->gl_bind_texture ||
        !h->gl_pixel_store_i || !h->gl_tex_image_2d || !h->gl_tex_sub_image_2d ||
        !h->gl_viewport) {
        return;
    }

    const char *vs_gl =
        "#version 330 core\n"
        "in vec2 pos;\n"
        "out vec2 v_uv;\n"
        "void main() {\n"
        "  v_uv = vec2((pos.x + 1.0) * 0.5, 1.0 - (pos.y + 1.0) * 0.5);\n"
        "  gl_Position = vec4(pos, 0.0, 1.0);\n"
        "}\n";
    const char *fs_gl =
        "#version 330 core\n"
        "in vec2 v_uv;\n"
        "uniform sampler2D u_tex;\n"
        "out vec4 frag_color;\n"
        "void main() { frag_color = texture(u_tex, v_uv); }\n";
    const char *vs_gles =
        "#version 100\n"
        "attribute vec2 pos;\n"
        "varying vec2 v_uv;\n"
        "void main() {\n"
        "  v_uv = vec2((pos.x + 1.0) * 0.5, 1.0 - (pos.y + 1.0) * 0.5);\n"
        "  gl_Position = vec4(pos, 0.0, 1.0);\n"
        "}\n";
    const char *fs_gles =
        "#version 100\n"
        "precision mediump float;\n"
        "varying vec2 v_uv;\n"
        "uniform sampler2D u_tex;\n"
        "void main() { gl_FragColor = texture2D(u_tex, v_uv); }\n";

    const char *vs_src = use_gles ? vs_gles : vs_gl;
    const char *fs_src = use_gles ? fs_gles : fs_gl;

    unsigned int vs = create_shader(GL_VERTEX_SHADER);
    shader_source(vs, 1, &vs_src, NULL);
    compile_shader(vs);
    int ok = 0;
    get_shader_iv(vs, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        delete_shader(vs);
        return;
    }

    unsigned int fs = create_shader(GL_FRAGMENT_SHADER);
    shader_source(fs, 1, &fs_src, NULL);
    compile_shader(fs);
    ok = 0;
    get_shader_iv(fs, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        delete_shader(vs);
        delete_shader(fs);
        return;
    }

    unsigned int prog = create_program();
    attach_shader(prog, vs);
    attach_shader(prog, fs);
    bind_attrib(prog, 0, "pos");
    link_program(prog);
    delete_shader(vs);
    delete_shader(fs);

    ok = 0;
    get_program_iv(prog, GL_LINK_STATUS, &ok);
    if (!ok) {
        h->gl_delete_program(prog);
        return;
    }

    static const float tri_verts[6] = {
        -1.0f, -1.0f,
         3.0f, -1.0f,
        -1.0f,  3.0f
    };

    if (h->gl_gen_vaos && h->gl_bind_vao) {
        h->gl_gen_vaos(1, &h->rgba_vao);
        h->gl_bind_vao(h->rgba_vao);
    }
    gen_buffers(1, &h->rgba_vbo);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, h->rgba_vbo);
    buffer_data(GL_ARRAY_BUFFER, (ptrdiff_t)sizeof(tri_verts), tri_verts, GL_STATIC_DRAW);
    h->gl_enable_attrib(0);
    h->gl_attrib_pointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
    h->gl_disable_attrib(0);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, 0);
    if (h->gl_bind_vao) {
        h->gl_bind_vao(0);
    }

    gen_textures(1, &h->rgba_tex);
    h->gl_active_texture(GL_TEXTURE0);
    h->gl_bind_texture(GL_TEXTURE_2D, h->rgba_tex);
    tex_param_i(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    tex_param_i(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
    tex_param_i(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    tex_param_i(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    h->gl_bind_texture(GL_TEXTURE_2D, 0);

    h->rgba_uni_tex = get_uniform_loc(prog, "u_tex");
    h->rgba_prog = prog;
}

void *spark_pip_egl_create(void *wl_display, void *wl_surface, int width, int height) {
    if (!wl_display || !wl_surface || width <= 0 || height <= 0) {
        return NULL;
    }

    struct SparkPipEgl *h = (struct SparkPipEgl *)calloc(1, sizeof(struct SparkPipEgl));
    if (!h) {
        return NULL;
    }

    h->lib_wl_egl = dlopen("libwayland-egl.so.1", RTLD_LAZY | RTLD_LOCAL);
    h->lib_egl = dlopen("libEGL.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (!h->lib_wl_egl || !h->lib_egl) {
        if (h->lib_wl_egl) dlclose(h->lib_wl_egl);
        if (h->lib_egl) dlclose(h->lib_egl);
        free(h);
        return NULL;
    }

    wl_egl_window_create_t wl_create = (wl_egl_window_create_t)dlsym(h->lib_wl_egl, "wl_egl_window_create");
    h->wl_resize = (wl_egl_window_resize_t)dlsym(h->lib_wl_egl, "wl_egl_window_resize");
    h->wl_destroy = (wl_egl_window_destroy_t)dlsym(h->lib_wl_egl, "wl_egl_window_destroy");

    eglGetDisplay_t get_display = (eglGetDisplay_t)dlsym(h->lib_egl, "eglGetDisplay");
    eglGetPlatformDisplay_t get_plat_display = (eglGetPlatformDisplay_t)dlsym(h->lib_egl, "eglGetPlatformDisplay");
    eglInitialize_t init_fn = (eglInitialize_t)dlsym(h->lib_egl, "eglInitialize");
    eglBindAPI_t bind_api = (eglBindAPI_t)dlsym(h->lib_egl, "eglBindAPI");
    eglChooseConfig_t choose_cfg = (eglChooseConfig_t)dlsym(h->lib_egl, "eglChooseConfig");
    eglCreateContext_t create_ctx = (eglCreateContext_t)dlsym(h->lib_egl, "eglCreateContext");
    eglCreateWindowSurface_t create_surf = (eglCreateWindowSurface_t)dlsym(h->lib_egl, "eglCreateWindowSurface");
    eglSwapInterval_t swap_interval = (eglSwapInterval_t)dlsym(h->lib_egl, "eglSwapInterval");
    h->make_current = (eglMakeCurrent_t)dlsym(h->lib_egl, "eglMakeCurrent");
    h->swap_buffers = (eglSwapBuffers_t)dlsym(h->lib_egl, "eglSwapBuffers");
    h->destroy_surface = (eglDestroySurface_t)dlsym(h->lib_egl, "eglDestroySurface");
    h->destroy_context = (eglDestroyContext_t)dlsym(h->lib_egl, "eglDestroyContext");
    h->terminate = (eglTerminate_t)dlsym(h->lib_egl, "eglTerminate");
    h->get_proc = (eglGetProcAddress_t)dlsym(h->lib_egl, "eglGetProcAddress");

    if (!wl_create || !h->wl_resize || !h->wl_destroy || !init_fn || !bind_api ||
        !choose_cfg || !create_ctx || !create_surf || !h->make_current ||
        !h->swap_buffers || !h->destroy_surface || !h->destroy_context ||
        !h->terminate || !h->get_proc) {
        goto fail;
    }

    h->display = EGL_NO_DISPLAY;
    if (get_plat_display) {
        h->display = get_plat_display(EGL_PLATFORM_WAYLAND_KHR, wl_display, NULL);
    }
    if (h->display == EGL_NO_DISPLAY && get_display) {
        h->display = get_display((EGLNativeDisplayType)wl_display);
    }
    if (h->display == EGL_NO_DISPLAY) {
        goto fail;
    }

    EGLint major = 0, minor = 0;
    if (!init_fn(h->display, &major, &minor)) {
        goto fail_term;
    }

    EGLConfig config = NULL;
    EGLint num_cfg = 0;
    EGLint ctx_attribs_gl33[] = { EGL_CONTEXT_MAJOR_VERSION, 3, EGL_CONTEXT_MINOR_VERSION, 3, EGL_NONE };
    EGLint ctx_attribs_gl[] = { EGL_NONE };
    EGLint ctx_attribs_gles3[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    EGLint ctx_attribs_gles2[] = { EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE };
    int use_gles = 0;

    EGLint cfg_gl_rgba[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 8,
        EGL_NONE
    };
    EGLint cfg_gl_rgb[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 0,
        EGL_NONE
    };
    EGLint cfg_gles_rgba[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 8,
        EGL_NONE
    };
    EGLint cfg_gles_rgb[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 0,
        EGL_NONE
    };

    if (bind_api(EGL_OPENGL_API)) {
        if (choose_cfg(h->display, cfg_gl_rgba, &config, 1, &num_cfg) && num_cfg > 0) {
            h->has_alpha = 1;
        } else if (choose_cfg(h->display, cfg_gl_rgb, &config, 1, &num_cfg) && num_cfg > 0) {
            h->has_alpha = 0;
        }
        if (config) {
            use_gles = 0;
            h->context = create_ctx(h->display, config, EGL_NO_CONTEXT, ctx_attribs_gl33);
            if (h->context == EGL_NO_CONTEXT) {
                h->context = create_ctx(h->display, config, EGL_NO_CONTEXT, ctx_attribs_gl);
            }
        }
    }
    if (h->context == EGL_NO_CONTEXT && bind_api(EGL_OPENGL_ES_API)) {
        config = NULL;
        num_cfg = 0;
        if (choose_cfg(h->display, cfg_gles_rgba, &config, 1, &num_cfg) && num_cfg > 0) {
            h->has_alpha = 1;
        } else if (choose_cfg(h->display, cfg_gles_rgb, &config, 1, &num_cfg) && num_cfg > 0) {
            h->has_alpha = 0;
        }
        if (config) {
            use_gles = 1;
            h->context = create_ctx(h->display, config, EGL_NO_CONTEXT, ctx_attribs_gles3);
            if (h->context == EGL_NO_CONTEXT) {
                h->context = create_ctx(h->display, config, EGL_NO_CONTEXT, ctx_attribs_gles2);
            }
        }
    }
    if (h->context == EGL_NO_CONTEXT) {
        fprintf(stderr, "[sparkmpv-pip] eglCreateContext failed\n");
        goto fail_term;
    }

    if (use_gles) {
        h->lib_gl = dlopen("libGLESv2.so.2", RTLD_LAZY | RTLD_LOCAL);
    } else {
        h->lib_gl = dlopen("libGL.so.1", RTLD_LAZY | RTLD_LOCAL);
        if (!h->lib_gl) {
            h->lib_gl = dlopen("libOpenGL.so.0", RTLD_LAZY | RTLD_LOCAL);
        }
    }

    h->wl_window = wl_create(wl_surface, width, height);
    if (!h->wl_window) {
        goto fail_ctx;
    }

    h->surface = create_surf(h->display, config, (EGLNativeWindowType)h->wl_window, NULL);
    if (h->surface == EGL_NO_SURFACE) {
        goto fail_wl;
    }

    if (!h->make_current(h->display, h->surface, h->surface, h->context)) {
        fprintf(stderr, "[sparkmpv-pip] eglMakeCurrent failed\n");
        goto fail_surf;
    }
    if (swap_interval) {
        swap_interval(h->display, 0);
    }

    g_last_get_proc = h->get_proc;
    g_last_lib_gl = h->lib_gl;
    h->gl_enable = (glEnable_t)spark_pip_egl_get_proc("glEnable");
    h->gl_disable = (glDisable_t)spark_pip_egl_get_proc("glDisable");
    h->gl_scissor = (glScissor_t)spark_pip_egl_get_proc("glScissor");
    h->gl_viewport = (glViewport_t)spark_pip_egl_get_proc("glViewport");
    h->gl_clear_color = (glClearColor_t)spark_pip_egl_get_proc("glClearColor");
    h->gl_clear = (glClear_t)spark_pip_egl_get_proc("glClear");
    h->gl_color_mask = (glColorMask_t)spark_pip_egl_get_proc("glColorMask");
    h->gl_blend_color = (glBlendColor_t)spark_pip_egl_get_proc("glBlendColor");
    h->gl_blend_equation = (glBlendEquation_t)spark_pip_egl_get_proc("glBlendEquation");
    h->gl_blend_func_separate = (glBlendFuncSeparate_t)spark_pip_egl_get_proc("glBlendFuncSeparate");
    h->gl_use_program = (glUseProgram_t)spark_pip_egl_get_proc("glUseProgram");
    h->gl_delete_program = (glDeleteProgram_t)spark_pip_egl_get_proc("glDeleteProgram");
    h->gl_bind_buffer = (glBindBuffer_t)spark_pip_egl_get_proc("glBindBuffer");
    h->gl_delete_buffers = (glDeleteBuffers_t)spark_pip_egl_get_proc("glDeleteBuffers");
    h->gl_gen_vaos = (glGenVertexArrays_t)spark_pip_egl_get_proc("glGenVertexArrays");
    h->gl_bind_vao = (glBindVertexArray_t)spark_pip_egl_get_proc("glBindVertexArray");
    h->gl_delete_vaos = (glDeleteVertexArrays_t)spark_pip_egl_get_proc("glDeleteVertexArrays");
    h->gl_enable_attrib = (glEnableVertexAttribArray_t)spark_pip_egl_get_proc("glEnableVertexAttribArray");
    h->gl_disable_attrib = (glDisableVertexAttribArray_t)spark_pip_egl_get_proc("glDisableVertexAttribArray");
    h->gl_attrib_pointer = (glVertexAttribPointer_t)spark_pip_egl_get_proc("glVertexAttribPointer");
    h->gl_draw_arrays = (glDrawArrays_t)spark_pip_egl_get_proc("glDrawArrays");
    h->gl_uniform_1i = (glUniform1i_t)spark_pip_egl_get_proc("glUniform1i");
    h->gl_delete_textures = (glDeleteTextures_t)spark_pip_egl_get_proc("glDeleteTextures");
    h->gl_active_texture = (glActiveTexture_t)spark_pip_egl_get_proc("glActiveTexture");
    h->gl_bind_texture = (glBindTexture_t)spark_pip_egl_get_proc("glBindTexture");
    h->gl_pixel_store_i = (glPixelStorei_t)spark_pip_egl_get_proc("glPixelStorei");
    h->gl_tex_image_2d = (glTexImage2D_t)spark_pip_egl_get_proc("glTexImage2D");
    h->gl_tex_sub_image_2d = (glTexSubImage2D_t)spark_pip_egl_get_proc("glTexSubImage2D");

    init_rgba_pass(h, use_gles);
    if (h->has_alpha) {
        init_alpha_pass(h, use_gles);
    }

    glGetString_t gl_get_string = (glGetString_t)spark_pip_egl_get_proc("glGetString");
    if (gl_get_string) {
        const unsigned char *ver = gl_get_string(GL_VERSION);
        const unsigned char *ren = gl_get_string(GL_RENDERER);
        fprintf(
            stderr,
            "[sparkmpv-pip] EGL ready (%s, alpha=%d): %s | %s\n",
            use_gles ? "GLES" : "OpenGL",
            h->has_alpha && h->alpha_prog ? 1 : 0,
            ver ? (const char *)ver : "?",
            ren ? (const char *)ren : "?"
        );
    } else {
        fprintf(stderr, "[sparkmpv-pip] warning: glGetString not resolved!\n");
    }

    h->width = width;
    h->height = height;
    return h;

fail_surf:
    h->destroy_surface(h->display, h->surface);
fail_wl:
    h->wl_destroy(h->wl_window);
fail_ctx:
    h->destroy_context(h->display, h->context);
fail_term:
    h->terminate(h->display);
fail:
    if (h->lib_gl) dlclose(h->lib_gl);
    dlclose(h->lib_wl_egl);
    dlclose(h->lib_egl);
    free(h);
    return NULL;
}

void spark_pip_egl_resize(void *handle, int width, int height) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (!h || width <= 0 || height <= 0) {
        return;
    }
    if (h->width != width || h->height != height) {
        h->wl_resize(h->wl_window, width, height, 0, 0);
        h->width = width;
        h->height = height;
    }
}

void spark_pip_egl_make_current(void *handle) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (h) {
        h->make_current(h->display, h->surface, h->surface, h->context);
        g_last_get_proc = h->get_proc;
        g_last_lib_gl = h->lib_gl;
    }
}

void spark_pip_egl_swap(void *handle) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (h) {
        h->swap_buffers(h->display, h->surface);
    }
}

void spark_pip_egl_fill_rect(void *handle, int x, int y_top, int w, int h_rect, float r, float g, float b, float a) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (!h || !h->gl_enable || !h->gl_disable || !h->gl_scissor || !h->gl_clear_color || !h->gl_clear) {
        return;
    }
    if (w <= 0 || h_rect <= 0) {
        return;
    }
    int y_gl = h->height - y_top - h_rect;
    h->gl_enable(GL_SCISSOR_TEST);
    h->gl_scissor(x, y_gl, w, h_rect);
    h->gl_clear_color(r, g, b, a);
    h->gl_clear(GL_COLOR_BUFFER_BIT);
    h->gl_disable(GL_SCISSOR_TEST);
}

void spark_pip_egl_draw_rgba(void *handle, const unsigned char *rgba, int tex_w, int tex_h) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (!h || !rgba || tex_w <= 0 || tex_h <= 0 || !h->rgba_prog || !h->rgba_vbo || !h->rgba_tex) {
        return;
    }

    h->gl_disable(GL_SCISSOR_TEST);
    h->gl_disable(GL_DEPTH_TEST);
    h->gl_disable(GL_CULL_FACE);
    h->gl_disable(GL_STENCIL_TEST);
    h->gl_disable(GL_BLEND);
    h->gl_color_mask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
    h->gl_viewport(0, 0, h->width, h->height);

    h->gl_active_texture(GL_TEXTURE0);
    h->gl_bind_texture(GL_TEXTURE_2D, h->rgba_tex);
    h->gl_pixel_store_i(GL_UNPACK_ALIGNMENT, 1);
    if (h->rgba_tex_w != tex_w || h->rgba_tex_h != tex_h) {
        h->gl_tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA, tex_w, tex_h, 0, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
        h->rgba_tex_w = tex_w;
        h->rgba_tex_h = tex_h;
    } else {
        h->gl_tex_sub_image_2d(GL_TEXTURE_2D, 0, 0, 0, tex_w, tex_h, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
    }

    h->gl_use_program(h->rgba_prog);
    h->gl_uniform_1i(h->rgba_uni_tex, 0);
    if (h->gl_bind_vao && h->rgba_vao) {
        h->gl_bind_vao(h->rgba_vao);
    }
    h->gl_bind_buffer(GL_ARRAY_BUFFER, h->rgba_vbo);
    h->gl_enable_attrib(0);
    h->gl_attrib_pointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
    h->gl_draw_arrays(GL_TRIANGLES, 0, 3);
    h->gl_disable_attrib(0);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, 0);
    if (h->gl_bind_vao) {
        h->gl_bind_vao(0);
    }
    h->gl_bind_texture(GL_TEXTURE_2D, 0);
    h->gl_use_program(0);
}

/*
 * Convert the rendered framebuffer into Wayland premultiplied RGBA:
 *   dst.rgb = dst.rgb * alpha
 *   dst.a   = alpha
 * Runs in one fullscreen triangle pass with GL_ZERO/GL_CONSTANT_ALPHA.
 */
void spark_pip_egl_apply_opacity(void *handle, float alpha) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (!h || !h->has_alpha || !h->alpha_prog || !h->alpha_vbo) {
        return;
    }
    if (alpha < 0.0f) alpha = 0.0f;
    if (alpha > 1.0f) alpha = 1.0f;

    h->gl_disable(GL_SCISSOR_TEST);
    h->gl_disable(GL_DEPTH_TEST);
    h->gl_disable(GL_CULL_FACE);
    h->gl_disable(GL_STENCIL_TEST);
    h->gl_color_mask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
    h->gl_viewport(0, 0, h->width, h->height);

    h->gl_enable(GL_BLEND);
    if (h->gl_blend_equation) {
        h->gl_blend_equation(GL_FUNC_ADD);
    }
    h->gl_blend_color(0.0f, 0.0f, 0.0f, alpha);
    h->gl_blend_func_separate(GL_ZERO, GL_CONSTANT_ALPHA, GL_CONSTANT_ALPHA, GL_ZERO);

    h->gl_use_program(h->alpha_prog);
    if (h->gl_bind_vao && h->alpha_vao) {
        h->gl_bind_vao(h->alpha_vao);
    }
    h->gl_bind_buffer(GL_ARRAY_BUFFER, h->alpha_vbo);
    h->gl_enable_attrib(0);
    h->gl_attrib_pointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
    h->gl_draw_arrays(GL_TRIANGLES, 0, 3);
    h->gl_disable_attrib(0);
    h->gl_bind_buffer(GL_ARRAY_BUFFER, 0);
    if (h->gl_bind_vao) {
        h->gl_bind_vao(0);
    }
    h->gl_use_program(0);
    h->gl_disable(GL_BLEND);
}

void spark_pip_egl_destroy(void *handle) {
    struct SparkPipEgl *h = (struct SparkPipEgl *)handle;
    if (!h) {
        return;
    }
    h->make_current(h->display, h->surface, h->surface, h->context);
    if (h->alpha_prog && h->gl_delete_program) {
        h->gl_delete_program(h->alpha_prog);
    }
    if (h->alpha_vbo && h->gl_delete_buffers) {
        h->gl_delete_buffers(1, &h->alpha_vbo);
    }
    if (h->alpha_vao && h->gl_delete_vaos) {
        h->gl_delete_vaos(1, &h->alpha_vao);
    }
    if (h->rgba_tex && h->gl_delete_textures) {
        h->gl_delete_textures(1, &h->rgba_tex);
    }
    if (h->rgba_prog && h->gl_delete_program) {
        h->gl_delete_program(h->rgba_prog);
    }
    if (h->rgba_vbo && h->gl_delete_buffers) {
        h->gl_delete_buffers(1, &h->rgba_vbo);
    }
    if (h->rgba_vao && h->gl_delete_vaos) {
        h->gl_delete_vaos(1, &h->rgba_vao);
    }
    h->make_current(h->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    if (h->surface != EGL_NO_SURFACE) {
        h->destroy_surface(h->display, h->surface);
    }
    if (h->wl_window) {
        h->wl_destroy(h->wl_window);
    }
    if (h->context != EGL_NO_CONTEXT) {
        h->destroy_context(h->display, h->context);
    }
    if (h->display != EGL_NO_DISPLAY) {
        h->terminate(h->display);
    }
    if (g_last_get_proc == h->get_proc) {
        g_last_get_proc = NULL;
    }
    if (g_last_lib_gl == h->lib_gl) {
        g_last_lib_gl = NULL;
    }
    if (h->lib_gl) {
        dlclose(h->lib_gl);
    }
    dlclose(h->lib_wl_egl);
    dlclose(h->lib_egl);
    free(h);
}
