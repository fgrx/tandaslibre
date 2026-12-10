use framework "Foundation"
use scripting additions

on run arguments
    set entries to {}
    with timeout of 120 seconds
        tell application id "com.apple.Music"
            if arguments is {} then
                set sourcePlaylists to every user playlist whose special kind is none
                repeat with sourcePlaylist in sourcePlaylists
                    set end of entries to {persistent ID of sourcePlaylist, name of sourcePlaylist}
                end repeat
            else
                repeat with selectedID in arguments
                    set sourcePlaylist to first user playlist whose persistent ID is (contents of selectedID) and special kind is none
                    set end of entries to {name of sourcePlaylist, count tracks of sourcePlaylist, my playlistPaths(sourcePlaylist)}
                end repeat
            end if
        end tell
    end timeout
    set jsonData to current application's NSJSONSerialization's dataWithJSONObject:entries options:0 |error|:(missing value)
    return (current application's NSString's alloc()'s initWithData:jsonData encoding:4) as text
end run

on playlistPaths(sourcePlaylist)
    set paths to {}
    tell application id "com.apple.Music"
        if (count file tracks of sourcePlaylist) is 0 then return paths
        try
            set locations to location of every file track of sourcePlaylist
        on error messageText number errorNumber
            -- A stale reference can make the bulk request fail. Recover the remaining files.
            if errorNumber is not in {-1728, -1700, -43} then error messageText number errorNumber
            set locations to {}
            repeat with sourceTrack in (get every file track of sourcePlaylist)
                try
                    set end of locations to location of sourceTrack
                on error messageText number errorNumber
                    if errorNumber is not in {-1728, -1700, -43} then error messageText number errorNumber
                end try
            end repeat
        end try
    end tell
    repeat with fileLocation in locations
        if contents of fileLocation is not missing value then
            try
                set end of paths to POSIX path of (contents of fileLocation)
            on error messageText number errorNumber
                if errorNumber is not in {-1728, -1700, -43} then error messageText number errorNumber
            end try
        end if
    end repeat
    return paths
end playlistPaths
