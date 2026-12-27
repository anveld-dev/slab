# Rerun's own C++ library, as they ship it, writing a flight log. SDK is `rerun_cpp_sdk.zip` from their release, unpacked:
#     cmake -B BUILD -S compare/cpp -DSDK=.../rerun_cpp_sdk -DCMAKE_BUILD_TYPE=Release && cmake --build BUILD -j8
# The first time it also builds Arrow, which takes a few minutes.
cmake_minimum_required(VERSION 3.16...3.27)
project(rerun_cpp_record LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
add_subdirectory(${SDK} rerun_sdk)
add_executable(record record.cpp)
# Theirs keeps Arrow to itself, and we hand it Arrow arrays.
target_link_libraries(record PRIVATE rerun_sdk rerun_arrow_target)
