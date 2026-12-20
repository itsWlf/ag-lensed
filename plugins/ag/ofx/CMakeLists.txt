# The Lensed effect for Maxon Autograph (org.lensed.autograph) and its test host.
# A copy of plugins/ofx/CMakeLists.txt for the sources of plugins/ag/ofx/src; the OpenFX headers, the generated rig field table (lensed_fields.inc), the lens copy script, and lensed.h are read from where the stock effect keeps them, so the two cannot drift apart.
# The plugin links the static library of engine/lensed-ffi (cargo build -p lensed-ffi --release).
# It is written as the OpenFX bundle lensed_autograph.ofx.bundle/Contents/<arch>/lensed_autograph.ofx, with the kernels and the lens library under Contents/Resources.

cmake_minimum_required(VERSION 3.20)
project(lensed_autograph LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

get_filename_component(LENSED_REPO "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
set(LENSED_OFX "${LENSED_REPO}/plugins/ofx")
if(WIN32)
  set(LENSED_FFI_DEFAULT "${LENSED_REPO}/engine/target/release/lensed_ffi.lib")
  set(LENSED_ARCH_DIR "Win64")
elseif(APPLE)
  set(LENSED_FFI_DEFAULT "${LENSED_REPO}/engine/target/release/liblensed_ffi.a")
  set(LENSED_ARCH_DIR "MacOS")
else()
  set(LENSED_FFI_DEFAULT "${LENSED_REPO}/engine/target/release/liblensed_ffi.a")
  set(LENSED_ARCH_DIR "Linux-x86-64")
endif()
set(LENSED_FFI_LIB "${LENSED_FFI_DEFAULT}" CACHE FILEPATH "Static library of engine/lensed-ffi")
set(LENSED_BUNDLE "${CMAKE_BINARY_DIR}/lensed_autograph.ofx.bundle" CACHE PATH "Bundle folder to write")

if(NOT EXISTS "${LENSED_FFI_LIB}")
  message(FATAL_ERROR "${LENSED_FFI_LIB} is missing: build engine/lensed-ffi in release first")
endif()

set(OFX_INCLUDE "${LENSED_OFX}/third_party/openfx/include")
set(LENSED_INCLUDE "${LENSED_REPO}/engine/lensed-ffi/include")
# The generated rig field table of the stock effect (lensed_fields.inc).
set(LENSED_FIELDS_INCLUDE "${LENSED_OFX}/src")

# System libraries the Rust static library needs (cargo rustc -p lensed-ffi --release --lib -- --print native-static-libs).
if(WIN32)
  set(LENSED_SYSTEM_LIBS opengl32 kernel32 ntdll userenv ws2_32 dbghelp advapi32 bcrypt ole32 oleaut32 user32 gdi32 shell32 propsys runtimeobject d3d12 dxgi)
  set(LENSED_WARNINGS /W4 /utf-8 /EHsc)
elseif(APPLE)
  set(LENSED_SYSTEM_LIBS "-framework QuartzCore" "-framework CoreGraphics" "-framework Metal" "-framework Foundation" "-framework CoreFoundation" "-framework OpenGL" objc iconv)
  set(LENSED_WARNINGS -Wall -Wextra)
else()
  set(LENSED_SYSTEM_LIBS pthread dl m)
  set(LENSED_WARNINGS -Wall -Wextra)
endif()

add_library(lensed_autograph MODULE src/lensed_ag.cpp src/lensed_ag_params.cpp src/lensed_ag_render.cpp src/lensed_ag_depth.cpp src/lensed_ag_camera.cpp src/lensed_ag_overlay.cpp)
target_include_directories(lensed_autograph PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/src" "${OFX_INCLUDE}" "${LENSED_INCLUDE}" "${LENSED_FIELDS_INCLUDE}")
target_link_libraries(lensed_autograph PRIVATE "${LENSED_FFI_LIB}" ${LENSED_SYSTEM_LIBS})
target_compile_options(lensed_autograph PRIVATE ${LENSED_WARNINGS})
if(MSVC)
  # A host that loads an msvcp140.dll older than the 14.40 STL this compiler targets crashes on a constexpr constructed std::mutex (Nuke 15.1 and 17.0, plugins/ofx).
  target_compile_definitions(lensed_autograph PRIVATE _DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR)
endif()
# The exported symbols are listed per platform below; the Rust symbols of the static library stay inside the binary.
set_target_properties(lensed_autograph PROPERTIES
  OUTPUT_NAME lensed_autograph
  PREFIX ""
  SUFFIX ".ofx"
  CXX_VISIBILITY_PRESET hidden
  VISIBILITY_INLINES_HIDDEN ON
  MSVC_RUNTIME_LIBRARY "MultiThreadedDLL"
  LIBRARY_OUTPUT_DIRECTORY "${LENSED_BUNDLE}/Contents/${LENSED_ARCH_DIR}"
  LIBRARY_OUTPUT_DIRECTORY_RELEASE "${LENSED_BUNDLE}/Contents/${LENSED_ARCH_DIR}")
if(APPLE)
  set_target_properties(lensed_autograph PROPERTIES OSX_DEPLOYMENT_TARGET 11.0)
  target_link_options(lensed_autograph PRIVATE "LINKER:-exported_symbol,_OfxGetPlugin" "LINKER:-exported_symbol,_OfxGetNumberOfPlugins")
elseif(UNIX)
  # The stock effect's version script exports the same symbols: the OpenFX entry points and the Lensed functions.
  target_link_options(lensed_autograph PRIVATE -Wl,--exclude-libs,ALL "-Wl,--version-script=${LENSED_OFX}/cmake/lensed_ofx.map" -static-libstdc++ -static-libgcc)
  set_property(TARGET lensed_autograph APPEND PROPERTY LINK_DEPENDS "${LENSED_OFX}/cmake/lensed_ofx.map")
endif()

# The resources the plugin reads at run time, as the stock bundle has them: the WGSL kernels and the lens library (copied by the stock effect's copy_lenses.cmake), the Python modules a host panel uses, the OpenFX licence, and the icons named after the plugin identifier.
add_custom_command(TARGET lensed_autograph POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E make_directory "${LENSED_BUNDLE}/Contents/Resources/kernels" "${LENSED_BUNDLE}/Contents/Resources/lenses" "${LENSED_BUNDLE}/Contents/Resources/python"
  COMMAND ${CMAKE_COMMAND} -E copy_directory "${LENSED_REPO}/kernels" "${LENSED_BUNDLE}/Contents/Resources/kernels"
  COMMAND ${CMAKE_COMMAND} "-DLENSES=${LENSED_REPO}/lenses" "-DDEST=${LENSED_BUNDLE}/Contents/Resources/lenses" -P "${LENSED_OFX}/cmake/copy_lenses.cmake"
  COMMAND ${CMAKE_COMMAND} -E copy "${LENSED_REPO}/host/py/lensed_host/usd.py" "${LENSED_BUNDLE}/Contents/Resources/python/usd.py"
  COMMAND ${CMAKE_COMMAND} -E copy "${LENSED_REPO}/host/py/lensed_host/lenslib.py" "${LENSED_BUNDLE}/Contents/Resources/python/lenslib.py"
  COMMAND ${CMAKE_COMMAND} -E copy "${LENSED_OFX}/third_party/openfx/LICENSE" "${LENSED_BUNDLE}/Contents/Resources/OpenFX-LICENSE.txt"
  COMMAND ${CMAKE_COMMAND} -E copy "${LENSED_REPO}/brand/lensed-mark-128.png" "${LENSED_BUNDLE}/Contents/Resources/org.lensed.autograph.png"
  COMMAND ${CMAKE_COMMAND} -E copy "${LENSED_REPO}/brand/lensed-mark.svg" "${LENSED_BUNDLE}/Contents/Resources/org.lensed.autograph.svg"
  VERBATIM)

# A macOS bundle carries an Info.plist and an ad hoc signature that seals its resources, so codesign --verify accepts it.
# This command runs after the one above, since the signature covers every file of the bundle; cmake/Info.plist.in is the stock template with this bundle's binary and identifier.
if(APPLE)
  file(STRINGS "${LENSED_REPO}/engine/lensed-ffi/Cargo.toml" LENSED_VERSION REGEX "^version *= *\"[^\"]+\"")
  string(REGEX REPLACE "^version *= *\"([^\"]+)\".*" "\\1" LENSED_VERSION "${LENSED_VERSION}")
  configure_file("${CMAKE_CURRENT_SOURCE_DIR}/cmake/Info.plist.in" "${CMAKE_CURRENT_BINARY_DIR}/Info.plist" @ONLY)
  add_custom_command(TARGET lensed_autograph POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy "${CMAKE_CURRENT_BINARY_DIR}/Info.plist" "${LENSED_BUNDLE}/Contents/Info.plist"
    COMMAND codesign --force --sign - "${LENSED_BUNDLE}"
    COMMAND codesign --verify --strict "${LENSED_BUNDLE}"
    VERBATIM)
endif()

add_executable(lensed_autograph_testhost ../testhost/testhost.cpp)
target_include_directories(lensed_autograph_testhost PRIVATE "${OFX_INCLUDE}" "${LENSED_FIELDS_INCLUDE}")
target_compile_options(lensed_autograph_testhost PRIVATE ${LENSED_WARNINGS})
if(UNIX)
  target_link_libraries(lensed_autograph_testhost PRIVATE ${CMAKE_DL_LIBS})
endif()
set_target_properties(lensed_autograph_testhost PROPERTIES MSVC_RUNTIME_LIBRARY "MultiThreadedDLL")
