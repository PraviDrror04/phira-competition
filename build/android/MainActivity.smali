.class public final Lorg/flos/phiraccb/MainActivity;
.super Le/k;
.source "r8-map-id-23f754eb30049d5327ba303f75ac1e110e0e4741564cb3f5d00dfa1de5cbef84"


# static fields
.field public static final synthetic A:I


# instance fields
.field public final y:Landroidx/activity/result/d;

.field public final z:Landroidx/activity/result/d;


# direct methods
.method public constructor <init>()V
    .locals 6

    .line 1
    invoke-direct {p0}, Le/k;-><init>()V

    .line 2
    .line 3
    .line 4
    new-instance v0, Landroidx/fragment/app/e0;

    .line 5
    .line 6
    const/4 v1, 0x3

    .line 7
    invoke-direct {v0, v1}, Landroidx/fragment/app/e0;-><init>(I)V

    .line 8
    .line 9
    .line 10
    new-instance v1, Lx2/e;

    .line 11
    .line 12
    const/4 v2, 0x0

    .line 13
    invoke-direct {v1, p0, v2}, Lx2/e;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 14
    .line 15
    .line 16
    iget-object v2, p0, Landroidx/activity/n;->k:Landroidx/activity/i;

    .line 17
    .line 18
    new-instance v3, Ljava/lang/StringBuilder;

    .line 19
    .line 20
    const-string v4, "activity_rq#"

    .line 21
    .line 22
    invoke-direct {v3, v4}, Ljava/lang/StringBuilder;-><init>(Ljava/lang/String;)V

    .line 23
    .line 24
    .line 25
    iget-object v5, p0, Landroidx/activity/n;->j:Ljava/util/concurrent/atomic/AtomicInteger;

    .line 26
    .line 27
    invoke-virtual {v5}, Ljava/util/concurrent/atomic/AtomicInteger;->getAndIncrement()I

    .line 28
    .line 29
    .line 30
    move-result v5

    .line 31
    invoke-virtual {v3, v5}, Ljava/lang/StringBuilder;->append(I)Ljava/lang/StringBuilder;

    .line 32
    .line 33
    .line 34
    invoke-virtual {v3}, Ljava/lang/StringBuilder;->toString()Ljava/lang/String;

    .line 35
    .line 36
    .line 37
    move-result-object v3

    .line 38
    invoke-virtual {v2, v3, p0, v0, v1}, Landroidx/activity/result/h;->c(Ljava/lang/String;Landroidx/activity/n;La;Landroidx/activity/result/c;)Landroidx/activity/result/d;

    .line 39
    .line 40
    .line 41
    move-result-object v0

    .line 42
    iput-object v0, p0, Lorg/flos/phiraccb/MainActivity;->y:Landroidx/activity/result/d;

    .line 43
    .line 44
    new-instance v0, Landroidx/fragment/app/e0;

    .line 45
    .line 46
    const/4 v1, 0x1

    .line 47
    invoke-direct {v0, v1}, Landroidx/fragment/app/e0;-><init>(I)V

    .line 48
    .line 49
    .line 50
    new-instance v1, Lx2/e;

    .line 51
    .line 52
    const/4 v2, 0x1

    .line 53
    invoke-direct {v1, p0, v2}, Lx2/e;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 54
    .line 55
    .line 56
    iget-object v2, p0, Landroidx/activity/n;->k:Landroidx/activity/i;

    .line 57
    .line 58
    new-instance v3, Ljava/lang/StringBuilder;

    .line 59
    .line 60
    invoke-direct {v3, v4}, Ljava/lang/StringBuilder;-><init>(Ljava/lang/String;)V

    .line 61
    .line 62
    .line 63
    iget-object v4, p0, Landroidx/activity/n;->j:Ljava/util/concurrent/atomic/AtomicInteger;

    .line 64
    .line 65
    invoke-virtual {v4}, Ljava/util/concurrent/atomic/AtomicInteger;->getAndIncrement()I

    .line 66
    .line 67
    .line 68
    move-result v4

    .line 69
    invoke-virtual {v3, v4}, Ljava/lang/StringBuilder;->append(I)Ljava/lang/StringBuilder;

    .line 70
    .line 71
    .line 72
    invoke-virtual {v3}, Ljava/lang/StringBuilder;->toString()Ljava/lang/String;

    .line 73
    .line 74
    .line 75
    move-result-object v3

    .line 76
    invoke-virtual {v2, v3, p0, v0, v1}, Landroidx/activity/result/h;->c(Ljava/lang/String;Landroidx/activity/n;La;Landroidx/activity/result/c;)Landroidx/activity/result/d;

    .line 77
    .line 78
    .line 79
    move-result-object v0

    .line 80
    iput-object v0, p0, Lorg/flos/phiraccb/MainActivity;->z:Landroidx/activity/result/d;

    .line 81
    .line 82
    return-void
.end method


# virtual methods
.method public final chooseFile()V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/a;

    .line 2
    .line 3
    const/4 v1, 0x2

    .line 4
    invoke-direct {v0, p0, v1}, Lx2/a;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 5
    .line 6
    .line 7
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final copy(Ljava/lang/String;)V
    .locals 3
    .annotation build Lc/a;
    .end annotation

    .line 1
    const-string v0, "text"

    .line 2
    .line 3
    invoke-static {p1, v0}, Lr2/c;->e(Ljava/lang/Object;Ljava/lang/String;)V

    .line 4
    .line 5
    .line 6
    const-string v1, "clipboard"

    .line 7
    .line 8
    invoke-virtual {p0, v1}, Landroid/content/Context;->getSystemService(Ljava/lang/String;)Ljava/lang/Object;

    .line 9
    .line 10
    .line 11
    move-result-object v1

    .line 12
    const-string v2, "null cannot be cast to non-null type android.content.ClipboardManager"

    .line 13
    .line 14
    invoke-static {v1, v2}, Lr2/c;->c(Ljava/lang/Object;Ljava/lang/String;)V

    .line 15
    .line 16
    .line 17
    check-cast v1, Landroid/content/ClipboardManager;

    .line 18
    .line 19
    invoke-static {v0, p1}, Landroid/content/ClipData;->newPlainText(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;

    .line 20
    .line 21
    .line 22
    move-result-object p1

    .line 23
    invoke-virtual {v1, p1}, Landroid/content/ClipboardManager;->setPrimaryClip(Landroid/content/ClipData;)V

    .line 24
    .line 25
    .line 26
    return-void
.end method

.method public final deleteUri(Landroid/net/Uri;)V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    const-string v0, "uri"

    .line 2
    .line 3
    invoke-static {p1, v0}, Lr2/c;->e(Ljava/lang/Object;Ljava/lang/String;)V

    .line 4
    .line 5
    .line 6
    new-instance v0, Lb0/n;

    .line 7
    .line 8
    const/4 v1, 0x2

    .line 9
    invoke-direct {v0, p0, v1, p1}, Lb0/n;-><init>(Ljava/lang/Object;ILjava/lang/Object;)V

    .line 10
    .line 11
    .line 12
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 13
    .line 14
    .line 15
    return-void
.end method

.method public final hykbLogin()V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/a;

    .line 2
    .line 3
    const/4 v1, 0x3

    .line 4
    invoke-direct {v0, p0, v1}, Lx2/a;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 5
    .line 6
    .line 7
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final hykbLogout()V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/a;

    .line 2
    .line 3
    const/4 v1, 0x1

    .line 4
    invoke-direct {v0, p0, v1}, Lx2/a;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 5
    .line 6
    .line 7
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final hykbStartFcm(Ljava/lang/String;)V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    const-string v0, "uid"

    .line 2
    .line 3
    invoke-static {p1, v0}, Lr2/c;->e(Ljava/lang/Object;Ljava/lang/String;)V

    .line 4
    .line 5
    .line 6
    new-instance v0, Lx2/c;

    .line 7
    .line 8
    const/4 v1, 0x1

    .line 9
    invoke-direct {v0, p0, p1, v1}, Lx2/c;-><init>(Lorg/flos/phiraccb/MainActivity;Ljava/lang/String;I)V

    .line 10
    .line 11
    .line 12
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 13
    .line 14
    .line 15
    return-void
.end method

.method public final hykbStopFcm()V
    .locals 1
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/b;

    .line 2
    .line 3
    invoke-direct {v0}, Ljava/lang/Object;-><init>()V

    .line 4
    .line 5
    .line 6
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 7
    .line 8
    .line 9
    return-void
.end method

.method public final hykbSwitchAccount()V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/a;

    .line 2
    .line 3
    const/4 v1, 0x0

    .line 4
    invoke-direct {v0, p0, v1}, Lx2/a;-><init>(Lorg/flos/phiraccb/MainActivity;I)V

    .line 5
    .line 6
    .line 7
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final onCreate(Landroid/os/Bundle;)V
    .locals 4

    .line 1
    invoke-virtual {p0}, Le/k;->k()Le/q;

    .line 2
    .line 3
    .line 4
    move-result-object v0

    .line 5
    const/4 v1, 0x1

    .line 6
    invoke-virtual {v0, v1}, Le/q;->h(I)Z

    .line 7
    .line 8
    .line 9
    invoke-super {p0, p1}, Le/k;->onCreate(Landroid/os/Bundle;)V

    .line 10
    .line 11
    .line 12
    new-instance p1, Lx2/f;

    .line 13
    .line 14
    invoke-direct {p1, p0}, Landroid/view/SurfaceView;-><init>(Landroid/content/Context;)V

    .line 15
    .line 16
    .line 17
    invoke-virtual {p1}, Landroid/view/SurfaceView;->getHolder()Landroid/view/SurfaceHolder;

    .line 18
    .line 19
    .line 20
    move-result-object v0

    .line 21
    invoke-interface {v0, p1}, Landroid/view/SurfaceHolder;->addCallback(Landroid/view/SurfaceHolder$Callback;)V

    .line 22
    .line 23
    .line 24
    invoke-virtual {p1, v1}, Landroid/view/View;->setFocusable(Z)V

    .line 25
    .line 26
    .line 27
    invoke-virtual {p1, v1}, Landroid/view/View;->setFocusableInTouchMode(Z)V

    .line 28
    .line 29
    .line 30
    invoke-virtual {p1}, Landroid/view/View;->requestFocus()Z

    .line 31
    .line 32
    .line 33
    invoke-virtual {p1, p1}, Landroid/view/View;->setOnTouchListener(Landroid/view/View$OnTouchListener;)V

    .line 34
    .line 35
    .line 36
    invoke-virtual {p0, p1}, Le/k;->setContentView(Landroid/view/View;)V

    .line 37
    .line 38
    .line 39
    invoke-virtual {p0}, Landroid/app/Activity;->getWindow()Landroid/view/Window;

    .line 40
    .line 41
    .line 42
    move-result-object v0

    .line 43
    new-instance v2, La1/g;

    .line 44
    .line 45
    invoke-direct {v2, p1}, La1/g;-><init>(Landroid/view/View;)V

    .line 46
    .line 47
    .line 48
    sget p1, Landroid/os/Build$VERSION;->SDK_INT:I

    .line 49
    .line 50
    const/16 v3, 0x1e

    .line 51
    .line 52
    if-lt p1, v3, :cond_0

    .line 53
    .line 54
    new-instance p1, Lk0/s1;

    .line 55
    .line 56
    invoke-static {v0}, Lk0/s;->l(Landroid/view/Window;)Landroid/view/WindowInsetsController;

    .line 57
    .line 58
    .line 59
    move-result-object v3

    .line 60
    invoke-direct {p1, v3, v2}, Lk0/s1;-><init>(Landroid/view/WindowInsetsController;La1/g;)V

    .line 61
    .line 62
    .line 63
    iput-object v0, p1, Lk0/s1;->p:Landroid/view/Window;

    .line 64
    .line 65
    goto :goto_0

    .line 66
    :cond_0
    const/16 v3, 0x1a

    .line 67
    .line 68
    if-lt p1, v3, :cond_1

    .line 69
    .line 70
    new-instance p1, Lk0/u1;

    .line 71
    .line 72
    invoke-direct {p1, v0, v2}, Lk0/s1;-><init>(Landroid/view/Window;La1/g;)V

    .line 73
    .line 74
    .line 75
    goto :goto_0

    .line 76
    :cond_1
    const/16 v3, 0x17

    .line 77
    .line 78
    if-lt p1, v3, :cond_2

    .line 79
    .line 80
    new-instance p1, Lk0/t1;

    .line 81
    .line 82
    invoke-direct {p1, v0, v2}, Lk0/s1;-><init>(Landroid/view/Window;La1/g;)V

    .line 83
    .line 84
    .line 85
    goto :goto_0

    .line 86
    :cond_2
    new-instance p1, Lk0/s1;

    .line 87
    .line 88
    invoke-direct {p1, v0, v2}, Lk0/s1;-><init>(Landroid/view/Window;La1/g;)V

    .line 89
    .line 90
    .line 91
    :goto_0
    invoke-virtual {p1, v1}, Lg1/m;->I(I)V

    .line 92
    .line 93
    .line 94
    const/4 v0, 0x2

    .line 95
    invoke-virtual {p1, v0}, Lg1/m;->I(I)V

    .line 96
    .line 97
    .line 98
    invoke-virtual {p0}, Landroid/content/Context;->getFilesDir()Ljava/io/File;

    .line 99
    .line 100
    .line 101
    move-result-object p1

    .line 102
    invoke-virtual {p1}, Ljava/io/File;->getAbsolutePath()Ljava/lang/String;

    .line 103
    .line 104
    .line 105
    move-result-object p1

    .line 106
    invoke-static {p1}, Lquad_native/QuadNative;->setDataPath(Ljava/lang/String;)V

    .line 107
    .line 108
    .line 109
    invoke-virtual {p0}, Landroid/content/Context;->getCacheDir()Ljava/io/File;

    .line 110
    .line 111
    .line 112
    move-result-object p1

    .line 113
    invoke-virtual {p1}, Ljava/io/File;->getAbsolutePath()Ljava/lang/String;

    .line 114
    .line 115
    .line 116
    move-result-object p1

    .line 117
    invoke-static {p1}, Lquad_native/QuadNative;->setTempDir(Ljava/lang/String;)V

    .line 118
    .line 119
    .line 120
    invoke-virtual {p0}, Le/k;->getResources()Landroid/content/res/Resources;

    .line 121
    .line 122
    .line 123
    move-result-object p1

    .line 124
    invoke-virtual {p1}, Landroid/content/res/Resources;->getDisplayMetrics()Landroid/util/DisplayMetrics;

    .line 125
    .line 126
    .line 127
    move-result-object p1

    .line 128
    iget v0, p1, Landroid/util/DisplayMetrics;->xdpi:F

    .line 129
    .line 130
    iget p1, p1, Landroid/util/DisplayMetrics;->ydpi:F

    .line 131
    .line 132
    invoke-static {v0, p1}, Ljava/lang/Math;->min(FF)F

    .line 133
    .line 134
    .line 135
    move-result p1

    .line 136
    float-to-int p1, p1

    .line 137
    invoke-static {p1}, Lquad_native/QuadNative;->setDpi(I)V

    .line 138
    .line 139
    .line 140
    invoke-static {p0}, Lquad_native/QuadNative;->initializeContext(Landroid/content/Context;)V

    .line 141
    .line 142
    .line 143
    invoke-static {p0}, Lquad_native/QuadNative;->activityOnCreate(Ljava/lang/Object;)V

    .line 144
    .line 145
    .line 146
    return-void
.end method

.method public final onDestroy()V
    .locals 0

    .line 1
    invoke-super {p0}, Le/k;->onDestroy()V

    .line 2
    .line 3
    .line 4
    invoke-static {}, Lquad_native/QuadNative;->releaseContext()V

    .line 5
    .line 6
    .line 7
    invoke-static {}, Lquad_native/QuadNative;->activityOnDestroy()V

    .line 8
    .line 9
    .line 10
    invoke-static {}, Lquad_native/QuadNative;->prprActivityOnDestroy()V

    .line 11
    .line 12
    .line 13
    return-void
.end method

.method public final onPause()V
    .locals 0

    .line 1
    invoke-super {p0}, Le/k;->onPause()V

    .line 2
    .line 3
    .line 4
    invoke-static {}, Lquad_native/QuadNative;->activityOnPause()V

    .line 5
    .line 6
    .line 7
    invoke-static {}, Lquad_native/QuadNative;->prprActivityOnPause()V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final onResume()V
    .locals 4

    .line 1
    invoke-super {p0}, Le/k;->onResume()V

    # ---- 强制 120Hz（比赛版改动）----
    # 1) preferredRefreshRate：API 23+ 通用，告诉 WindowManager 首选刷新率
    invoke-virtual {p0}, Landroid/app/Activity;->getWindow()Landroid/view/Window;
    move-result-object v0

    invoke-virtual {v0}, Landroid/view/Window;->getAttributes()Landroid/view/WindowManager$LayoutParams;
    move-result-object v1

    const/high16 v2, 0x42f00000    # 120.0f

    iput v2, v1, Landroid/view/WindowManager$LayoutParams;->preferredRefreshRate:F

    invoke-virtual {v0, v1}, Landroid/view/Window;->setAttributes(Landroid/view/WindowManager$LayoutParams;)V

    # 2) API 30+ 的 setFrameRate(F, I)，第二参数 1 = FIXED_SOURCE（强制切换显示模式）
    #    低版本没有这个方法，用 try/catch 吞掉 NoSuchMethodError
    :try_start_fr
    const/4 v3, 0x1

    const/high16 v2, 0x42f00000    # 120.0f

    invoke-virtual {v0, v2, v3}, Landroid/view/Window;->setFrameRate(FI)V
    :try_end_fr
    .catch Ljava/lang/Throwable; {:try_start_fr .. :try_end_fr} :catch_fr

    :catch_fr
    invoke-static {}, Lquad_native/QuadNative;->activityOnResume()V

    .line 5
    .line 6
    .line 7
    invoke-static {}, Lquad_native/QuadNative;->prprActivityOnResume()V

    .line 8
    .line 9
    .line 10
    return-void
.end method

.method public final openUrl(Ljava/lang/String;)V
    .locals 2
    .annotation build Lc/a;
    .end annotation

    .line 1
    const-string v0, "url"

    .line 2
    .line 3
    invoke-static {p1, v0}, Lr2/c;->e(Ljava/lang/Object;Ljava/lang/String;)V

    .line 4
    .line 5
    .line 6
    new-instance v0, Lx2/c;

    .line 7
    .line 8
    const/4 v1, 0x0

    .line 9
    invoke-direct {v0, p0, p1, v1}, Lx2/c;-><init>(Lorg/flos/phiraccb/MainActivity;Ljava/lang/String;I)V

    .line 10
    .line 11
    .line 12
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 13
    .line 14
    .line 15
    return-void
.end method

.method public final setFullScreen(Z)V
    .locals 1
    .annotation build Lc/a;
    .end annotation

    .line 1
    new-instance v0, Lx2/d;

    .line 2
    .line 3
    invoke-direct {v0, p0, p1}, Lx2/d;-><init>(Lorg/flos/phiraccb/MainActivity;Z)V

    .line 4
    .line 5
    .line 6
    invoke-virtual {p0, v0}, Landroid/app/Activity;->runOnUiThread(Ljava/lang/Runnable;)V

    .line 7
    .line 8
    .line 9
    return-void
.end method

.method public final showExportDialog(Ljava/lang/String;)V
    .locals 1
    .annotation build Lc/a;
    .end annotation

    .line 1
    const-string v0, "name"

    .line 2
    .line 3
    invoke-static {p1, v0}, Lr2/c;->e(Ljava/lang/Object;Ljava/lang/String;)V

    .line 4
    .line 5
    .line 6
    iget-object v0, p0, Lorg/flos/phiraccb/MainActivity;->z:Landroidx/activity/result/d;

    .line 7
    .line 8
    invoke-virtual {v0, p1}, Landroidx/activity/result/d;->w0(Ljava/lang/Object;)V

    .line 9
    .line 10
    .line 11
    return-void
.end method
