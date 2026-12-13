# Copies the lens library a bundle ships: LENSES into DEST, without the linked collection folders a working copy may hold, named in SKIP below.
# Run with cmake -P, and set LENSES and DEST with -D.
# A file in DEST that this run does not write is removed, with a folder that leaves empty, so a bundle built again holds the lenses of the source folder alone.
# The stored gallery previews are left out with the collection folders, since the plugin reads lens files alone.

# Sets CMP0009, so the search does not follow a link, and CMP0057, for IN_LIST.
cmake_minimum_required(VERSION 3.20)

set(SKIP "p2p" "anamorphic-patents" ".thumbs")

file(GLOB_RECURSE found RELATIVE "${LENSES}" "${LENSES}/*")
set(wanted "")
foreach(rel IN LISTS found)
  # A link to a collection folder is listed as an entry of its own, which is not a file to copy.
  if(IS_DIRECTORY "${LENSES}/${rel}")
    continue()
  endif()
  set(keep TRUE)
  foreach(folder IN LISTS SKIP)
    if(rel MATCHES "^${folder}/")
      set(keep FALSE)
    endif()
  endforeach()
  if(keep)
    list(APPEND wanted "${rel}")
    get_filename_component(dir "${DEST}/${rel}" DIRECTORY)
    file(MAKE_DIRECTORY "${dir}")
    configure_file("${LENSES}/${rel}" "${DEST}/${rel}" COPYONLY)
  endif()
endforeach()

file(GLOB_RECURSE there RELATIVE "${DEST}" "${DEST}/*")
foreach(rel IN LISTS there)
  if(NOT rel IN_LIST wanted)
    file(REMOVE "${DEST}/${rel}")
  endif()
endforeach()

# A folder left empty by the removals is removed too, deepest first.
file(GLOB_RECURSE folders LIST_DIRECTORIES true RELATIVE "${DEST}" "${DEST}/*")
list(SORT folders ORDER DESCENDING)
foreach(rel IN LISTS folders)
  if(IS_DIRECTORY "${DEST}/${rel}")
    file(GLOB inside "${DEST}/${rel}/*")
    if(NOT inside)
      file(REMOVE_RECURSE "${DEST}/${rel}")
    endif()
  endif()
endforeach()
