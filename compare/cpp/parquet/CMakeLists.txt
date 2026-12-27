# Arrow's own C++ Parquet reader, as a second opinion on the Parquet files that Slab writes.
#     cmake -B BUILD -S compare/cpp/parquet -DCMAKE_BUILD_TYPE=Release && cmake --build BUILD -j8
# The first time it also downloads and builds Arrow, which takes a few minutes. The older Arrow that Rerun's C++ library comes
# with won't do: its reader refuses vectors with nulls among them.
cmake_minimum_required(VERSION 3.25)
project(parquet_cpp LANGUAGES C CXX)
include(ExternalProject)
set(CMAKE_CXX_STANDARD 20)
set(ARROW "https://github.com/apache/arrow/releases/download/apache-arrow-27.0.0/apache-arrow-27.0.0.tar.gz" CACHE STRING "Arrow's source, on the web or on disk")
set(AT ${CMAKE_CURRENT_BINARY_DIR}/arrow)
set(LIBS ${AT}/lib/libparquet.a ${AT}/lib/libarrow.a ${AT}/lib/libarrow_bundled_dependencies.a)
ExternalProject_Add(arrow_cpp PREFIX ${AT} URL ${ARROW} SOURCE_SUBDIR cpp
    URL_HASH SHA512=628f9671ff98b12a999f1d5cb5e2ed81ab326eded3440f9ce0706d6e200c5e6379b0c351ac0f23fcb08757784a58691f0c67517ba87e0dd510414439ee4c3f2b
    CMAKE_ARGS -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=${AT} -DCMAKE_INSTALL_LIBDIR=lib
        -DBUILD_WARNING_LEVEL=PRODUCTION -DARROW_DEPENDENCY_SOURCE=BUNDLED -DARROW_BUILD_SHARED=OFF -DARROW_BUILD_STATIC=ON
        -DARROW_PARQUET=ON -DARROW_IPC=ON -DARROW_WITH_ZSTD=ON -DARROW_COMPUTE=OFF -DARROW_MIMALLOC=OFF -DARROW_JEMALLOC=OFF
    BUILD_BYPRODUCTS ${LIBS})
add_executable(parquet parquet.cpp)
add_dependencies(parquet arrow_cpp)
target_compile_definitions(parquet PRIVATE ARROW_STATIC PARQUET_STATIC)
target_include_directories(parquet PRIVATE ${AT}/include)
find_package(Threads REQUIRED)
target_link_libraries(parquet PRIVATE ${LIBS} Threads::Threads ${CMAKE_DL_LIBS})
