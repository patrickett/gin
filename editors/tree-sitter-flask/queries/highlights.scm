(comment) @comment

(section "#" @keyword)
(section_name) @keyword

(key) @property
(entry ":" @punctuation.delimiter)

(string) @string
(version) @number
(package_name) @type
(requirement "@" @punctuation.delimiter)

["[" "]"] @punctuation.bracket
(list "," @punctuation.delimiter)
