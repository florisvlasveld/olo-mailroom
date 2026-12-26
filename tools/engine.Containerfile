# What WPE WebKit needs to be built for Fedora 44: the tools, and what Fedora's own
# webkitgtk package asks for.
FROM registry.fedoraproject.org/fedora:44
RUN dnf -y install --setopt=install_weak_deps=False dnf-plugins-core cmake ninja-build gcc-c++ clang lld ruby perl python3 gperf unifdef git-core patch xz zstd binutils \
 && dnf -y builddep --setopt=install_weak_deps=False webkitgtk && dnf clean all
# The page process is Rust on WebKit's C interface.
RUN dnf -y install --setopt=install_weak_deps=False rust cargo clippy rustfmt && dnf clean all
# (WebKit's build finds this by itself. It is for GitHub, where a build may have to go on in a second run.)
RUN dnf -y install --setopt=install_weak_deps=False ccache && dnf clean all
