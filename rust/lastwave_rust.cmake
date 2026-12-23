# Opt-in CMake integration for the Rust static libraries under rust/.
# Not included by app/src/main/cpp/CMakeLists.txt by default so existing
# builds remain untouched until verified with Android NDK + cargo-ndk or
# rustup Android targets.

function(lastwave_add_rust_staticlib TARGET_NAME PACKAGE_NAME)
    if(ANDROID_ABI STREQUAL "arm64-v8a")
        set(_RUST_TARGET "aarch64-linux-android")
        set(_RUST_LINKER_ENV "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER")
    elseif(ANDROID_ABI STREQUAL "armeabi-v7a")
        set(_RUST_TARGET "armv7-linux-androideabi")
        set(_RUST_LINKER_ENV "CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER")
    elseif(ANDROID_ABI STREQUAL "x86_64")
        set(_RUST_TARGET "x86_64-linux-android")
        set(_RUST_LINKER_ENV "CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER")
    else()
        message(FATAL_ERROR "Unsupported ANDROID_ABI for Rust build: ${ANDROID_ABI}")
    endif()

    find_program(CARGO_EXECUTABLE cargo REQUIRED)
    set(_RUST_WORKSPACE "${CMAKE_CURRENT_LIST_DIR}")
    set(_RUST_PROFILE_DIR "${_RUST_WORKSPACE}/target/${_RUST_TARGET}/release")
    set(_RUST_LIB "${_RUST_PROFILE_DIR}/lib${PACKAGE_NAME}.a")

    add_custom_command(
        OUTPUT "${_RUST_LIB}"
        COMMAND "${CMAKE_COMMAND}" -E env
            "${_RUST_LINKER_ENV}=${CMAKE_C_COMPILER}"
            "${CARGO_EXECUTABLE}" build
            --manifest-path "${_RUST_WORKSPACE}/Cargo.toml"
            -p "${PACKAGE_NAME}"
            --target "${_RUST_TARGET}"
            --release
        WORKING_DIRECTORY "${_RUST_WORKSPACE}"
        COMMENT "Building Rust static library ${PACKAGE_NAME} (${_RUST_TARGET})"
        VERBATIM
    )
    add_custom_target("${TARGET_NAME}_build" DEPENDS "${_RUST_LIB}")
    add_library("${TARGET_NAME}" STATIC IMPORTED GLOBAL)
    set_target_properties("${TARGET_NAME}" PROPERTIES
        IMPORTED_LOCATION "${_RUST_LIB}"
        INTERFACE_INCLUDE_DIRECTORIES "${_RUST_WORKSPACE}/include"
    )
    add_dependencies("${TARGET_NAME}" "${TARGET_NAME}_build")
endfunction()
