# Relocatable CMake package config for the Laminar v1.1.0 SDK (Windows x64)
# Usage:
#   list(APPEND CMAKE_PREFIX_PATH "path/to/laminar-sdk/cmake")
#   find_package(Laminar REQUIRED)
#   target_link_libraries(my_app PRIVATE Laminar::laminar)

get_filename_component(_LAMINAR_SDK_ROOT "${CMAKE_CURRENT_LIST_DIR}/.." ABSOLUTE)

if(NOT TARGET Laminar::laminar)
    add_library(Laminar::laminar SHARED IMPORTED)
    set_target_properties(Laminar::laminar PROPERTIES
        IMPORTED_LOCATION "${_LAMINAR_SDK_ROOT}/bin/laminar.dll"
        IMPORTED_IMPLIB "${_LAMINAR_SDK_ROOT}/lib/laminar.dll.lib"
        INTERFACE_INCLUDE_DIRECTORIES "${_LAMINAR_SDK_ROOT}/include"
    )
endif()

set(Laminar_FOUND TRUE)
set(Laminar_VERSION "1.1.0")
set(Laminar_INCLUDE_DIRS "${_LAMINAR_SDK_ROOT}/include")
set(Laminar_RUNTIME_DLL "${_LAMINAR_SDK_ROOT}/bin/laminar.dll")

unset(_LAMINAR_SDK_ROOT)
