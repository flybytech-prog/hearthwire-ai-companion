// Test helper (tst_askpass, tst_webengineenv): the sockets of this network
// namespace that are open to the network, read from /proc/self/net. A
// program under test shares the namespace, so a listener it opens shows up
// here even when its own /proc/<pid>/fd can't be read (not dumpable).
#pragma once

#include <QByteArray>
#include <QFile>
#include <QList>
#include <QString>
#include <QStringList>

#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>

#include <algorithm>

// One INET or INET6 socket of this network namespace (/proc/self/net/*).
struct InetSocket {
    QByteArray table; // tcp, tcp6, udp, udp6
    QByteArray local; // address:port, hex as the kernel shows it
    QByteArray state; // 0A = TCP listen, 07 = UDP bound and not connected
    QByteArray inode;
};

// Every socket in the namespace that is open to the network: a TCP listener
// or a UDP socket that is bound and not connected. By inode.
inline QList<InetSocket> openSockets()
{
    QList<InetSocket> found;
    for (const char *table : {"tcp", "tcp6", "udp", "udp6"}) {
        QFile file(QStringLiteral("/proc/self/net/") + QLatin1String(table));
        if (!file.open(QIODevice::ReadOnly))
            continue;
        const QList<QByteArray> lines = file.readAll().split('\n');
        for (qsizetype i = 1; i < lines.size(); ++i) {
            const QList<QByteArray> fields = lines.at(i).simplified().split(' ');
            if (fields.size() < 10)
                continue;
            const bool tcp = table[0] == 't';
            const QByteArray &state = fields.at(3);
            if ((tcp && state != "0A") || (!tcp && state != "07"))
                continue;
            found.append({QByteArray(table), fields.at(1), state, fields.at(9)});
        }
    }
    return found;
}

// The open sockets in `now` that are not in `before` (by inode), as text.
inline QStringList newSockets(const QList<InetSocket> &before, const QList<InetSocket> &now)
{
    QStringList fresh;
    for (const InetSocket &socket : now) {
        const bool old = std::any_of(before.cbegin(), before.cend(),
                                     [&socket](const InetSocket &other) { return other.inode == socket.inode; });
        if (!old)
            fresh.append(QString::fromLatin1(socket.table + ' ' + socket.local + ' ' + socket.state + " inode "
                                             + socket.inode));
    }
    return fresh;
}

// A UDP socket bound to a free port (IPv6, else IPv4), closed with it.
struct BoundUdp {
    int fd = -1;
    BoundUdp()
    {
        fd = ::socket(AF_INET6, SOCK_DGRAM | SOCK_CLOEXEC, 0);
        if (fd >= 0) {
            sockaddr_in6 address {};
            address.sin6_family = AF_INET6;
            address.sin6_addr = in6addr_loopback;
            if (::bind(fd, reinterpret_cast<sockaddr *>(&address), sizeof(address)) == 0)
                return;
            ::close(fd);
        }
        fd = ::socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
        if (fd < 0)
            return;
        sockaddr_in address {};
        address.sin_family = AF_INET;
        address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        if (::bind(fd, reinterpret_cast<sockaddr *>(&address), sizeof(address)) != 0) {
            ::close(fd);
            fd = -1;
        }
    }
    ~BoundUdp()
    {
        if (fd >= 0)
            ::close(fd);
    }
    BoundUdp(const BoundUdp &) = delete;
    BoundUdp &operator=(const BoundUdp &) = delete;
};
