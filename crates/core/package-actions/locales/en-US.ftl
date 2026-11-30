# Asked in a terminal before `app install` installs a package file that nobody the person trusts
# vouches for: $app and $version name it, and $key is the short fingerprint of the key that
# signed it, which a person compares with the one its maker gave them.
install-unverified = { $app } { $version } is from an unverified publisher. Nobody you trust vouches for its key, { $key }.
# What installing such a file gives it: no more than any other app.
install-unverified-ordinary = It installs as an ordinary app and keeps only its own records.
install-unverified-ask = Install it anyway? [y/N]
# With no terminal to ask on, the install stops and says how to answer the question at once.
install-unverified-pass-yes = Add --yes to install it anyway.
# An attestor the person named does not vouch for the file either.
install-unverified-attestor = { $attestor } doesn't vouch for it either. Add --yes to install it anyway.
install-unverified-declined = Not installed.
