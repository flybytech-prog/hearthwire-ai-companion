# hearthwire-hyprland: the plasmoid's QML in a plain Qt Quick (Material)
# app, through the private Hearthwire.Compat.* stand-ins (task 008 plan-v1
# §2.1-2.2). Task 012: single instance and notifications on the session bus,
# a .desktop file and install rules. Task 013: Qt WebEngine for the Chat tab
# (ChatWebView.qml), its sandbox always on (src/WebEngineEnv.h).
#
# Build out of tree only, e.g.
#   cmake -S app -B "$TMPDIR/hw-app" -G Ninja && cmake --build "$TMPDIR/hw-app"
#   ctest --test-dir "$TMPDIR/hw-app" --output-on-failure
#
# Options:
#   HW_FIXTURES=ON   test build: the helper never runs, every command is
#                    answered from fixtures/; adds --config-dir/--shots/--checks.
#                    Never for a release.
#   HW_TESTS=ON      C++ unit tests and the tests/qml run under the stand-ins.
#   HW_HELPER_PYTHON the python3 the helper runs with (absolute; no PATH lookup).
#
# Install (release builds only; a fixture build refuses):
#   cmake --install <build> --prefix /usr
# installs exactly bin/hearthwire-hyprland,
# lib/hearthwire-hyprland/hearthwire-askpass (0755; the helper takes it only
# at that literal path, root-owned) and
# share/applications/hearthwire-hyprland.desktop. The icon "hearthwire" ships
# with the helper (packaging/arch-hyprland/PKGBUILD installs it next to the
# app), not here; tests and planted plugins never install.
cmake_minimum_required(VERSION 3.21)
project(hearthwire-hyprland VERSION 1.3.2 LANGUAGES CXX)
include(GNUInstallDirs)

if(CMAKE_BINARY_DIR STREQUAL CMAKE_SOURCE_DIR)
    message(FATAL_ERROR "Build out of tree (for example in $TMPDIR).")
endif()

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

option(HW_FIXTURES "Test build answering from fixtures; the helper never runs" OFF)
option(HW_TESTS "Build the unit tests and the QML test runner" ON)
set(HW_HELPER_PYTHON "/usr/bin/python3" CACHE STRING "Absolute path of the python3 that runs the helper")
if(NOT IS_ABSOLUTE "${HW_HELPER_PYTHON}")
    message(FATAL_ERROR "HW_HELPER_PYTHON must be an absolute path")
endif()

# Widgets: QApplication, QSystemTrayIcon and QMenu (task 016, the tray).
set(hw_qt_components Gui Widgets Qml Quick QuickControls2 DBus WebEngineQuick)
if(HW_TESTS)
    list(APPEND hw_qt_components Test QuickTest)
endif()
find_package(Qt6 6.8 REQUIRED COMPONENTS ${hw_qt_components})
find_package(Python3 REQUIRED COMPONENTS Interpreter)
qt_standard_project_setup(REQUIRES 6.8)
# No RUNPATH at all (review-6-security LOW-1). qt_standard_project_setup()
# sets the install RPATH to $ORIGIN:$ORIGIN/../lib, and CMake pads the
# build-tree RUNPATH with ':' to that length for the install rewrite: empty
# entries, which ld.so reads as the current folder. The app has no libraries
# of its own; every one it needs is in the system's folders.
set(CMAKE_INSTALL_RPATH "")
qt_policy(SET QTP0004 NEW)

# --- Hardening (task 017 B; review-4-security Info 4/5), for everything
# built here, so the static modules linked into both binaries (the helper
# runner, the settings store, askpass's own code) get it too, not just the
# executables' own files (check_install.py --cmakelists pins this block):
# - _FORTIFY_SOURCE=3 where the optimizer runs (it warns at -O0); -U first,
#   so a distribution's own -D_FORTIFY_SOURCE in CXXFLAGS (makepkg) is
#   replaced, not redefined;
# - stack protector and stack clash protection; CET (-fcf-protection) on x86
#   only, other targets reject it;
# - PIE, checked at configure time (a non-PIE link would fail the build, not
#   fall back);
# - all symbols bound at start (-z now) and RELRO, so the GOT is read-only.
# The QML debugger is pinned OFF on both binaries further down.
include(CheckPIESupported)
check_pie_supported(OUTPUT_VARIABLE hw_pie_output LANGUAGES CXX)
if(NOT CMAKE_CXX_LINK_PIE_SUPPORTED)
    message(FATAL_ERROR "The C++ linker can't make a PIE: ${hw_pie_output}")
endif()
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
add_compile_options(
    $<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-U_FORTIFY_SOURCE>
    $<$<CONFIG:Release,RelWithDebInfo,MinSizeRel>:-D_FORTIFY_SOURCE=3>
    -fstack-protector-strong
    -fstack-clash-protection)
if(CMAKE_SYSTEM_PROCESSOR MATCHES "^(x86_64|AMD64|i[3-6]86)$")
    add_compile_options(-fcf-protection)
endif()
add_link_options(-Wl,-z,relro -Wl,-z,now)

# Every QML module lands in build/qml/<URI path>, which tooling also reads.
set(QT_QML_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/qml)

set(HW_PLASMOID ${CMAKE_CURRENT_SOURCE_DIR}/../plasmoid)
set(HW_SYNCED ${CMAKE_BINARY_DIR}/synced)

# --- The plasmoid's files, import lines rewritten (tools/sync_plasmoid.py).
# All of them, ChatWebView.qml (Qt WebEngine) included.
execute_process(
    COMMAND ${Python3_EXECUTABLE} -I ${CMAKE_CURRENT_SOURCE_DIR}/tools/sync_plasmoid.py
            --source ${HW_PLASMOID} --dest ${HW_SYNCED} --list
    OUTPUT_VARIABLE hw_synced_names
    RESULT_VARIABLE hw_sync_result)
if(NOT hw_sync_result EQUAL 0)
    message(FATAL_ERROR "sync_plasmoid.py failed")
endif()
file(GLOB hw_plasmoid_inputs CONFIGURE_DEPENDS
    ${HW_PLASMOID}/contents/ui/* ${HW_PLASMOID}/contents/config/*
    ${CMAKE_CURRENT_SOURCE_DIR}/tools/sync_plasmoid.py)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${hw_plasmoid_inputs})

string(REPLACE "\n" ";" hw_synced_names "${hw_synced_names}")
set(hw_plasmoid_qml)
set(hw_plasmoid_resources)
foreach(name IN LISTS hw_synced_names)
    if(name STREQUAL "")
        continue()
    endif()
    set(file ${HW_SYNCED}/${name})
    set_source_files_properties(${file} PROPERTIES QT_RESOURCE_ALIAS ${name})
    if(name MATCHES "\\.(qml|js)$")
        list(APPEND hw_plasmoid_qml ${file})
    else()
        list(APPEND hw_plasmoid_resources ${file})
    endif()
endforeach()

qt_add_qml_module(hwplasmoid
    URI Hearthwire.Plasmoid
    VERSION 1.0
    STATIC
    QML_FILES ${hw_plasmoid_qml}
    RESOURCES ${hw_plasmoid_resources})

# --- Stand-in modules: app/qml/Hearthwire/Compat/<name>/*.qml plus C++.
function(hw_compat name)
    set(dir ${CMAKE_CURRENT_SOURCE_DIR}/qml/Hearthwire/Compat/${name})
    file(GLOB qml_files CONFIGURE_DEPENDS ${dir}/*.qml)
    foreach(file IN LISTS qml_files)
        get_filename_component(base ${file} NAME)
        set_source_files_properties(${file} PROPERTIES QT_RESOURCE_ALIAS ${base})
        if(base STREQUAL "Units.qml")
            set_source_files_properties(${file} PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
        endif()
    endforeach()
    qt_add_qml_module(hwcompat_${name}
        URI Hearthwire.Compat.${name}
        VERSION 1.0
        STATIC
        QML_FILES ${qml_files}
        SOURCES ${ARGN})
    target_include_directories(hwcompat_${name} PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/src)
    target_link_libraries(hwcompat_${name} PRIVATE Qt6::Quick Qt6::QuickControls2)
endfunction()

hw_compat(Kirigami src/KirigamiCompat.h src/KirigamiCompat.cpp src/ThemeWatcher.h src/ThemeWatcher.cpp
    src/IconSupport.h src/IconSupport.cpp src/TextScale.h src/TextScale.cpp)
# Task 026: TextScale reads the XDG Settings portal.
target_link_libraries(hwcompat_Kirigami PUBLIC Qt6::DBus)
# Task 016 item 9: the bundled fallback icons (app/icons, MIT, drawn for the
# project) and Hearthwire's own from assets/, under :/hearthwire/icons
# (IconSupport.h). Used only when the icon theme lacks a name.
file(GLOB hw_bundled_icons CONFIGURE_DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/icons/*.svg)
file(GLOB hw_own_icons CONFIGURE_DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/../assets/hearthwire*.svg)
foreach(file IN LISTS hw_bundled_icons hw_own_icons)
    get_filename_component(base ${file} NAME)
    set_source_files_properties(${file} PROPERTIES QT_RESOURCE_ALIAS ${base})
endforeach()
qt_add_resources(hwcompat_Kirigami hwicons
    PREFIX /hearthwire/icons
    FILES ${hw_bundled_icons} ${hw_own_icons})
hw_compat(PlasmaComponents)
hw_compat(PlasmaExtras)
hw_compat(PlasmaCore)
hw_compat(Plasmoid src/PlasmoidHost.h src/PlasmoidHost.cpp src/ConfigStore.h src/ConfigStore.cpp src/OmarchyGrammar.h)
hw_compat(Plasma5Support src/ProcessRunner.h src/ProcessRunner.cpp src/HelperCommand.h src/HelperCommand.cpp
    src/OmarchyGrammar.h)
target_compile_definitions(hwcompat_Plasma5Support PRIVATE HW_HELPER_PYTHON="${HW_HELPER_PYTHON}")
hw_compat(KCMUtils)
hw_compat(Notification src/Notifier.h src/Notifier.cpp)
target_link_libraries(hwcompat_Notification PUBLIC Qt6::DBus)
hw_compat(Configuration)

# --- The app's Qt Quick Controls style: Material, with the few controls that
# need Kirigami's sizing or the theme's own colours (QQuickStyle::setStyle in
# main.cpp).
set(hw_style_files)
foreach(name IN ITEMS CheckBox ComboBox RadioButton Switch ToolTip)
    set_source_files_properties(qml/Hearthwire/Style/${name}.qml PROPERTIES QT_RESOURCE_ALIAS ${name}.qml)
    list(APPEND hw_style_files qml/Hearthwire/Style/${name}.qml)
endforeach()
# QtQuick.Controls imports the style with its own version and the style
# passes it on to Material (`auto`), so the module is versioned as Qt is.
qt_add_qml_module(hwstyle
    URI Hearthwire.Style
    VERSION 6.0
    STATIC
    QML_FILES ${hw_style_files}
    IMPORTS QtQuick.Controls.Material/auto)
target_link_libraries(hwstyle PRIVATE Qt6::Quick Qt6::QuickControls2)

# --- The About page's values (task 012 R4 P2c), read once at configure time:
# plasmoid/metadata.json (Website, BugReportUrl, License, Authors[].Name) and
# the .desktop file's Comment, into the generated AboutInfo.h. Every value
# must match a fixed character set (URLs: https only), so nothing in them can
# end a C++ string or carry anything else.
set(hw_metadata ${HW_PLASMOID}/metadata.json)
set(hw_desktop_file ${CMAKE_CURRENT_SOURCE_DIR}/data/hearthwire-hyprland.desktop)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${hw_metadata} ${hw_desktop_file})
file(READ ${hw_metadata} hw_metadata_json)
string(JSON hw_about_website GET "${hw_metadata_json}" KPlugin Website)
string(JSON hw_about_bugs GET "${hw_metadata_json}" KPlugin BugReportUrl)
string(JSON hw_about_license GET "${hw_metadata_json}" KPlugin License)
string(JSON hw_authors_count LENGTH "${hw_metadata_json}" KPlugin Authors)
if(NOT hw_authors_count MATCHES "^[1-9][0-9]*$")
    message(FATAL_ERROR "metadata.json: no KPlugin.Authors")
endif()
set(hw_about_authors "")
math(EXPR hw_authors_last "${hw_authors_count} - 1")
foreach(index RANGE ${hw_authors_last})
    string(JSON hw_author GET "${hw_metadata_json}" KPlugin Authors ${index} Name)
    if(hw_about_authors STREQUAL "")
        set(hw_about_authors "${hw_author}")
    else()
        string(APPEND hw_about_authors ", ${hw_author}")
    endif()
endforeach()
file(STRINGS ${hw_desktop_file} hw_desktop_comment REGEX "^Comment=")
list(LENGTH hw_desktop_comment hw_comment_count)
if(NOT hw_comment_count EQUAL 1)
    message(FATAL_ERROR "${hw_desktop_file}: needs exactly one Comment= line")
endif()
string(REGEX REPLACE "^Comment=" "" hw_about_comment "${hw_desktop_comment}")
foreach(var IN ITEMS hw_about_website hw_about_bugs)
    if(NOT "${${var}}" MATCHES "^https://[A-Za-z0-9./_-]+$")
        message(FATAL_ERROR "About: ${var} is not a plain https URL")
    endif()
endforeach()
foreach(var IN ITEMS hw_about_license hw_about_authors hw_about_comment)
    if(NOT "${${var}}" MATCHES "^[A-Za-z0-9][A-Za-z0-9 .,()_+-]*$")
        message(FATAL_ERROR "About: ${var} has characters outside [A-Za-z0-9 .,()_+-]")
    endif()
endforeach()
set(HW_GENERATED ${CMAKE_BINARY_DIR}/generated)
configure_file(src/AboutInfo.h.in ${HW_GENERATED}/AboutInfo.h @ONLY)

# --- The app.
qt_add_executable(hearthwire-hyprland
    src/main.cpp
    src/CoreDumps.h
    src/LocalizedContext.h src/LocalizedContext.cpp
    src/IconProvider.h
    src/ImportPaths.h
    src/ImportTrust.h src/ImportTrust.cpp
    src/UrlGuard.h
    src/WebEngineEnv.h
    src/SignalQuit.h src/SignalQuit.cpp)

file(GLOB hw_app_qml CONFIGURE_DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/qml/Hearthwire/App/*.qml
    ${CMAKE_CURRENT_SOURCE_DIR}/qml/Hearthwire/App/*.js)
if(NOT HW_FIXTURES)
    list(FILTER hw_app_qml EXCLUDE REGEX "/SpikeChecks\\.qml$")
endif()
foreach(file IN LISTS hw_app_qml)
    get_filename_component(base ${file} NAME)
    set_source_files_properties(${file} PROPERTIES QT_RESOURCE_ALIAS ${base})
endforeach()
qt_add_qml_module(hearthwire-hyprland
    URI Hearthwire.App
    VERSION 1.0
    DEPENDENCIES Hearthwire.Compat.Plasmoid
    QML_FILES ${hw_app_qml}
    SOURCES src/AppTools.h src/AppTools.cpp src/SingleInstance.h src/SingleInstance.cpp src/OmarchyGrammar.h
        src/Tray.h src/Tray.cpp)
target_include_directories(hearthwire-hyprland PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/src ${HW_GENERATED})
target_compile_definitions(hearthwire-hyprland PRIVATE HW_VERSION="${PROJECT_VERSION}")

# Task 015 B4: the app's wording catalog (LocalizedContext.h), every build.
qt_add_resources(hearthwire-hyprland wording
    PREFIX /hearthwire/wording
    BASE wording
    FILES wording/hyprland.json)

if(HW_FIXTURES)
    target_compile_definitions(hearthwire-hyprland PRIVATE HW_FIXTURES)
    qt_add_resources(hearthwire-hyprland fixtures
        PREFIX /hearthwire/fixtures
        BASE fixtures
        FILES fixtures/replies.json fixtures/snapshot.json)
endif()

target_link_libraries(hearthwire-hyprland PRIVATE
    Qt6::Gui Qt6::Widgets Qt6::Qml Qt6::Quick Qt6::QuickControls2 Qt6::DBus Qt6::WebEngineQuick
    hwplasmoidplugin hwstyleplugin
    hwcompat_Kirigamiplugin hwcompat_PlasmaComponentsplugin hwcompat_PlasmaExtrasplugin
    hwcompat_PlasmaCoreplugin hwcompat_Plasmoidplugin hwcompat_Plasma5Supportplugin
    hwcompat_KCMUtilsplugin hwcompat_Notificationplugin hwcompat_Configurationplugin)

# The plasmoid's own images, where its ../images/ URLs point.
file(GLOB hw_images CONFIGURE_DEPENDS ${HW_PLASMOID}/contents/images/*)
qt_add_resources(hearthwire-hyprland plasmoid_images
    PREFIX /qt/qml/Hearthwire/images
    BASE ${HW_PLASMOID}/contents/images
    FILES ${hw_images})

# --- hearthwire-askpass (task 013 P2): the app-mode vault's passphrase
# window (askpass/Askpass.h). Its code and window are a static QML module
# that the binary and tst_askpass both link. It reuses ImportPaths.h,
# ImportTrust, UrlGuard and the theme reader (ThemeWatcher) unchanged; no
# D-Bus, no WebEngine, no network module.
set_source_files_properties(askpass/AskpassWindow.qml PROPERTIES QT_RESOURCE_ALIAS AskpassWindow.qml)
qt_add_qml_module(hwaskpass
    URI Hearthwire.Askpass
    VERSION 1.0
    STATIC
    QML_FILES askpass/AskpassWindow.qml
    SOURCES askpass/Askpass.h askpass/Askpass.cpp
        src/ImportPaths.h src/ImportTrust.h src/ImportTrust.cpp src/UrlGuard.h
        src/ThemeWatcher.h src/ThemeWatcher.cpp)
target_include_directories(hwaskpass PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/askpass ${CMAKE_CURRENT_SOURCE_DIR}/src)
target_link_libraries(hwaskpass PUBLIC Qt6::Gui Qt6::Qml Qt6::Quick Qt6::QuickControls2)

qt_add_executable(hearthwire-askpass askpass/main.cpp)
target_link_libraries(hearthwire-askpass PRIVATE hwaskpass hwaskpassplugin)
# No QML import scan: it would scan all of app/ and link every
# Hearthwire.Compat.* plugin (the helper runner, the settings store, ...)
# into the binary. Its one static module is linked above; Qt's own modules
# load from Qt's folder.
set_target_properties(hearthwire-askpass PROPERTIES QT_QML_MODULE_NO_IMPORT_SCAN TRUE)
# Never the QML debugger in either binary, whatever QT_ENABLE_QML_DEBUG says
# elsewhere (the property is initialized from that variable); the rest of the
# hardening is the block near the top (check_install.py --cmakelists).
set_property(TARGET hearthwire-hyprland hearthwire-askpass PROPERTY QT_ENABLE_QML_DEBUG OFF)

# Folders the install makes are 0755 whatever the umask (the helper refuses
# a group- or other-writable folder above hearthwire-askpass).
set(CMAKE_INSTALL_DEFAULT_DIRECTORY_PERMISSIONS
    OWNER_READ OWNER_WRITE OWNER_EXECUTE GROUP_READ GROUP_EXECUTE WORLD_READ WORLD_EXECUTE)

# --- Install: the binary and its .desktop file (its name is the app id,
# setDesktopFileName and the notifications' desktop-entry hint).
if(HW_FIXTURES)
    install(CODE "message(FATAL_ERROR \"A fixture build (HW_FIXTURES=ON) is for tests only and can't be installed\")")
else()
    install(TARGETS hearthwire-hyprland RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
    # A literal lib/, never CMAKE_INSTALL_LIBDIR (lib64 on some systems): the
    # helper looks only at /usr/lib/hearthwire-hyprland/hearthwire-askpass.
    install(TARGETS hearthwire-askpass RUNTIME DESTINATION lib/hearthwire-hyprland
        PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE GROUP_READ GROUP_EXECUTE WORLD_READ WORLD_EXECUTE)
    install(FILES data/hearthwire-hyprland.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications
        PERMISSIONS OWNER_READ OWNER_WRITE GROUP_READ WORLD_READ)
    # The Omarchy bar plugin (task 015 phase P): plain files 0644 in a 0755
    # folder; the helper copies them into the user's plugin folder.
    install(DIRECTORY omarchy-bar/hearthwire-usage
        DESTINATION ${CMAKE_INSTALL_DATADIR}/hearthwire-hyprland/omarchy-bar
        FILE_PERMISSIONS OWNER_READ OWNER_WRITE GROUP_READ WORLD_READ
        DIRECTORY_PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE GROUP_READ GROUP_EXECUTE WORLD_READ WORLD_EXECUTE)
endif()

if(HW_TESTS)
    enable_testing()
    add_subdirectory(tests)
endif()
