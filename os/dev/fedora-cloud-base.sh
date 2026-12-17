# Sourced by the retained Fedora builder and the desktop install cycle.
# Both verify the original image identity, including when a prepared disk is reused.
# Fedora-Cloud-44-1.7-ARCH-CHECKSUM, verified with the Fedora 44 primary key.
case "$TILO_VM_ARCH" in
  x86_64) default_fedora_sha256=28680fe5b371a5a82ebf43a31926e086a168e59949d03969c5093e7071f90b7f ;;
  aarch64) default_fedora_sha256=55c60a3b80d3616a08705afd0459e75fe9f03c54aba7a46e4002a41a72fa0d5b ;;
  *) die "unsupported guest architecture: $TILO_VM_ARCH" ;;
esac
default_fedora_url="https://download.fedoraproject.org/pub/fedora/linux/releases/44/Cloud/$TILO_VM_ARCH/images/Fedora-Cloud-Base-Generic-44-1.7.$TILO_VM_ARCH.qcow2"
